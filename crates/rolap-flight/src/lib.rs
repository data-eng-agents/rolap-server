//! Apache Arrow Flight SQL DirectQuery Server (`ADR-0018`, P3.1).
//!
//! Exposes OLAP semantic cubes over Apache Arrow Flight SQL gRPC so Power BI
//! Desktop / Power BI Service (`.mez` custom connector + `Odbc`/`Arrow Flight`)
//! and BI/Python clients execute DirectQuery SQL without any raw warehouse
//! bypass. Every SQL query translates through `rolap-pgwire::translate_cube_sql`
//! into `rolap-ir` + `QueryRunner`, enforcing `ADR-0001` row-level security,
//! `rolap-governor` guardrails, and `query_log` auditing.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use arrow::array::{BooleanArray, Float64Array, Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use arrow_flight::encode::FlightDataEncoderBuilder;
use arrow_flight::flight_service_server::{FlightService, FlightServiceServer};
use arrow_flight::sql::metadata::SqlInfoDataBuilder;
use arrow_flight::sql::server::FlightSqlService;
use arrow_flight::sql::{
    CommandGetCatalogs, CommandGetDbSchemas, CommandGetSqlInfo, CommandGetTableTypes,
    CommandGetTables, CommandStatementQuery, ProstMessageExt, SqlInfo, TicketStatementQuery,
};
use arrow_flight::{
    FlightDescriptor, FlightEndpoint, FlightInfo, HandshakeRequest, HandshakeResponse, Ticket,
};
use futures_util::{stream, Stream, StreamExt};
use prost::bytes::Bytes;
use prost::Message;
use rolap_audit::{EventDispatcher, EventStatus, EventType, SystemEvent};
use rolap_pgwire::{
    translate_cube_sql, OrderBySpec, PgColumnDef, PgError, TranslatedPlan,
};
use rolap_semantic::rbac::UserPrincipal;
use rolap_xmla::execute::{self, ExecuteError};
use rolap_xmla::routes::AppState;
use rolap_xmla::runner::{QueryRequest, QueryRunner};
use serde_json::Value;
use tonic::metadata::{MetadataMap, MetadataValue};
use tonic::transport::{Identity, Server, ServerTlsConfig};
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

const MAX_SESSION_TOKENS: usize = 4096;
const MAX_STATEMENT_HANDLES: usize = 4096;

/// Transport-neutral authentication hook implemented by `rolap-server`
/// (supports `ROLAP_USERS_JSON` / `[[users]]` Basic credentials + OIDC/HS256 JWTs).
#[async_trait::async_trait]
pub trait FlightAuthenticator: Send + Sync {
    fn authenticate_basic(&self, username: &str, password: &str) -> Option<UserPrincipal>;
    async fn authenticate_bearer(&self, token: &str) -> Option<UserPrincipal>;
}

#[derive(Clone)]
pub struct RolapFlightSqlService {
    app: AppState,
    auth: Arc<dyn FlightAuthenticator>,
    dispatcher: Option<Arc<EventDispatcher>>,
    sessions: Arc<RwLock<HashMap<String, UserPrincipal>>>,
    handles: Arc<RwLock<HashMap<String, String>>>,
}

impl RolapFlightSqlService {
    pub fn new(
        app: AppState,
        auth: Arc<dyn FlightAuthenticator>,
        dispatcher: Option<Arc<EventDispatcher>>,
    ) -> Self {
        Self {
            app,
            auth,
            dispatcher,
            sessions: Arc::new(RwLock::new(HashMap::new())),
            handles: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn into_flight_server(self) -> FlightServiceServer<Self> {
        FlightServiceServer::new(self)
    }

    fn issue_session_token(&self, principal: UserPrincipal) -> String {
        let token = format!("rfs_{}", Uuid::new_v4().simple());
        let mut guard = self.sessions.write().unwrap_or_else(|p| p.into_inner());
        if guard.len() >= MAX_SESSION_TOKENS {
            if let Some(oldest_key) = guard.keys().next().cloned() {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(token.clone(), principal);
        token
    }

    fn store_statement_handle(&self, sql: &str) -> String {
        let handle = format!("stmt_{}", Uuid::new_v4().simple());
        let mut guard = self.handles.write().unwrap_or_else(|p| p.into_inner());
        if guard.len() >= MAX_STATEMENT_HANDLES {
            if let Some(oldest_key) = guard.keys().next().cloned() {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(handle.clone(), sql.to_string());
        handle
    }

    fn resolve_statement_handle(&self, handle_bytes: &[u8]) -> Result<String, Status> {
        let raw = std::str::from_utf8(handle_bytes)
            .map_err(|_| Status::invalid_argument("statement_handle is not valid UTF-8"))?;
        let guard = self.handles.read().unwrap_or_else(|p| p.into_inner());
        if let Some(sql) = guard.get(raw) {
            return Ok(sql.clone());
        }
        if raw.starts_with("stmt_") {
            return Err(Status::not_found("unknown or expired Flight SQL statement handle"));
        }
        Ok(raw.to_string())
    }

    async fn authenticate_metadata(&self, metadata: &MetadataMap) -> Result<UserPrincipal, Status> {
        let auth_val = metadata
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .ok_or_else(|| Status::unauthenticated("missing authorization metadata"))?;

        if let Some(token) = auth_val
            .strip_prefix("Bearer ")
            .or_else(|| auth_val.strip_prefix("bearer "))
            .map(str::trim)
        {
            if let Some(session_principal) = self
                .sessions
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .get(token)
                .cloned()
            {
                return Ok(session_principal);
            }
            return self
                .auth
                .authenticate_bearer(token)
                .await
                .ok_or_else(|| Status::unauthenticated("invalid bearer token"));
        }

        if let Some(encoded) = auth_val
            .strip_prefix("Basic ")
            .or_else(|| auth_val.strip_prefix("basic "))
            .map(str::trim)
        {
            let decoded = base64_decode(encoded)
                .ok_or_else(|| Status::unauthenticated("malformed Basic auth encoding"))?;
            let text = String::from_utf8(decoded)
                .map_err(|_| Status::unauthenticated("Basic auth is not valid UTF-8"))?;
            let (user, pass) = text
                .split_once(':')
                .ok_or_else(|| Status::unauthenticated("Basic auth missing separator"))?;
            return self
                .auth
                .authenticate_basic(user, pass)
                .ok_or_else(|| Status::unauthenticated("invalid username or password"));
        }

        Err(Status::unauthenticated("unsupported authorization scheme"))
    }

    async fn authenticate_handshake(
        &self,
        metadata: &MetadataMap,
        payload: &[u8],
    ) -> Result<UserPrincipal, Status> {
        if metadata.get("authorization").is_some() {
            return self.authenticate_metadata(metadata).await;
        }
        let text = std::str::from_utf8(payload)
            .map_err(|_| Status::unauthenticated("handshake payload is not valid UTF-8"))?
            .trim();
        if let Some(token) = text
            .strip_prefix("Bearer ")
            .or_else(|| text.strip_prefix("bearer "))
            .map(str::trim)
        {
            return self
                .auth
                .authenticate_bearer(token)
                .await
                .ok_or_else(|| Status::unauthenticated("invalid handshake bearer token"));
        }
        if let Some(encoded) = text
            .strip_prefix("Basic ")
            .or_else(|| text.strip_prefix("basic "))
            .map(str::trim)
        {
            let decoded = base64_decode(encoded)
                .ok_or_else(|| Status::unauthenticated("malformed handshake Basic auth"))?;
            let creds = String::from_utf8(decoded)
                .map_err(|_| Status::unauthenticated("handshake Basic auth is not UTF-8"))?;
            let (u, p) = creds
                .split_once(':')
                .ok_or_else(|| Status::unauthenticated("handshake credentials missing ':'"))?;
            return self
                .auth
                .authenticate_basic(u, p)
                .ok_or_else(|| Status::unauthenticated("invalid credentials"));
        }
        if let Some((u, p)) = text.split_once(':') {
            return self
                .auth
                .authenticate_basic(u, p)
                .ok_or_else(|| Status::unauthenticated("invalid credentials"));
        }
        Err(Status::unauthenticated("Flight SQL handshake requires credentials"))
    }
}

/// Start an Arrow Flight SQL DirectQuery gRPC server on `addr` with optional TLS.
pub async fn serve(
    addr: SocketAddr,
    app: AppState,
    auth: Arc<dyn FlightAuthenticator>,
    dispatcher: Option<Arc<EventDispatcher>>,
    tls_pem: Option<(Vec<u8>, Vec<u8>)>,
) -> anyhow::Result<()> {
    let service = RolapFlightSqlService::new(app, auth, dispatcher);
    let mut builder = Server::builder();
    if let Some((cert, key)) = tls_pem {
        let tls = ServerTlsConfig::new().identity(Identity::from_pem(cert, key));
        builder = builder.tls_config(tls)?;
    }
    tracing::info!(target: "flight", bind = %addr, "Arrow Flight SQL DirectQuery server listening");
    builder
        .add_service(FlightServiceServer::new(service))
        .serve(addr)
        .await
        .map_err(|e| anyhow::anyhow!("Arrow Flight SQL server stopped: {e}"))
}

#[async_trait::async_trait]
impl FlightSqlService for RolapFlightSqlService {
    type FlightService = Self;

    async fn register_sql_info(&self, _id: i32, _result: &SqlInfo) {}

    async fn do_handshake(
        &self,
        request: Request<Streaming<HandshakeRequest>>,
    ) -> Result<
        Response<Pin<Box<dyn Stream<Item = Result<HandshakeResponse, Status>> + Send>>>,
        Status,
    > {
        let metadata = request.metadata().clone();
        let mut stream = request.into_inner();
        let first = stream
            .next()
            .await
            .transpose()?
            .unwrap_or(HandshakeRequest {
                protocol_version: 0,
                payload: Bytes::new(),
            });

        let principal = self
            .authenticate_handshake(&metadata, &first.payload)
            .await?;
        let token = self.issue_session_token(principal);
        let bearer_header = format!("Bearer {token}");

        let reply = HandshakeResponse {
            protocol_version: first.protocol_version,
            payload: Bytes::from(token),
        };
        let out_stream = stream::iter(vec![Ok(reply)]);
        let mut resp = Response::new(Box::pin(out_stream)
            as Pin<Box<dyn Stream<Item = Result<HandshakeResponse, Status>> + Send>>);
        if let Ok(mv) = MetadataValue::try_from(&bearer_header) {
            resp.metadata_mut().insert("authorization", mv);
        }
        Ok(resp)
    }

    async fn get_flight_info_catalogs(
        &self,
        query: CommandGetCatalogs,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = catalogs_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_catalogs(
        &self,
        _query: CommandGetCatalogs,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(catalogs_schema());
        let names = self.app.catalog_names();
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![Arc::new(StringArray::from(names))],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_schemas(
        &self,
        query: CommandGetDbSchemas,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = schemas_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_schemas(
        &self,
        query: CommandGetDbSchemas,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(schemas_schema());
        let mut catalog_col: Vec<Option<String>> = Vec::new();
        let mut db_schema_col: Vec<String> = Vec::new();
        for cat in self.app.catalog_names() {
            if query
                .catalog
                .as_deref()
                .is_some_and(|want| !want.eq_ignore_ascii_case(&cat))
            {
                continue;
            }
            if query
                .db_schema_filter_pattern
                .as_deref()
                .is_some_and(|pat| !sql_like_matches(pat, &cat))
            {
                continue;
            }
            catalog_col.push(Some(cat.clone()));
            db_schema_col.push(cat);
        }
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(StringArray::from(catalog_col)),
                Arc::new(StringArray::from(db_schema_col)),
            ],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_tables(
        &self,
        query: CommandGetTables,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = tables_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_tables(
        &self,
        query: CommandGetTables,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(tables_schema());
        let mut cat_names: Vec<Option<String>> = Vec::new();
        let mut schema_names: Vec<Option<String>> = Vec::new();
        let mut table_names: Vec<String> = Vec::new();
        let mut table_types: Vec<String> = Vec::new();

        for cat in self.app.catalog_names() {
            if query
                .catalog
                .as_deref()
                .is_some_and(|want| !want.eq_ignore_ascii_case(&cat))
            {
                continue;
            }
            if query
                .db_schema_filter_pattern
                .as_deref()
                .is_some_and(|pat| !sql_like_matches(pat, &cat))
            {
                continue;
            }
            let Some(model) = self.app.model_for_catalog(Some(&cat)) else {
                continue;
            };
            for cube in model.cubes() {
                if query
                    .table_name_filter_pattern
                    .as_deref()
                    .is_some_and(|pat| !sql_like_matches(pat, &cube.name))
                {
                    continue;
                }
                if !query.table_types.is_empty()
                    && !query
                        .table_types
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case("VIEW"))
                {
                    continue;
                }
                cat_names.push(Some(cat.clone()));
                schema_names.push(Some(cat.clone()));
                table_names.push(cube.name.clone());
                table_types.push("VIEW".to_string());
            }
        }

        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(StringArray::from(cat_names)),
                Arc::new(StringArray::from(schema_names)),
                Arc::new(StringArray::from(table_names)),
                Arc::new(StringArray::from(table_types)),
            ],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_table_types(
        &self,
        query: CommandGetTableTypes,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let schema = table_types_schema();
        let info = build_flight_info(descriptor, &schema, query.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_table_types(
        &self,
        _query: CommandGetTableTypes,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let schema = Arc::new(table_types_schema());
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![Arc::new(StringArray::from(vec!["VIEW"]))],
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_sql_info(
        &self,
        query: CommandGetSqlInfo,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let data = build_sql_info_data()?;
        let payload = query.as_any().encode_to_vec();
        let batch = query
            .into_builder(&data)
            .build()
            .map_err(|e| Status::internal(e.to_string()))?;
        let schema = batch.schema();
        let info = build_flight_info(descriptor, &schema, payload)?;
        Ok(Response::new(info))
    }

    async fn do_get_sql_info(
        &self,
        query: CommandGetSqlInfo,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        self.authenticate_metadata(request.metadata()).await?;
        let data = build_sql_info_data()?;
        let batch = query
            .into_builder(&data)
            .build()
            .map_err(|e| Status::internal(e.to_string()))?;
        let schema = batch.schema();
        encode_batches(schema, vec![batch])
    }

    async fn get_flight_info_statement(
        &self,
        query: CommandStatementQuery,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        let _principal = self.authenticate_metadata(request.metadata()).await?;
        let descriptor = request.into_inner();
        let plan = translate_cube_sql(&self.app, &query.query).map_err(pg_err_to_status)?;
        let schema = schema_for_plan(&plan);
        let handle = self.store_statement_handle(&query.query);
        let ticket = TicketStatementQuery {
            statement_handle: Bytes::from(handle),
        };
        let info = build_flight_info(descriptor, &schema, ticket.as_any().encode_to_vec())?;
        Ok(Response::new(info))
    }

    async fn do_get_statement(
        &self,
        ticket: TicketStatementQuery,
        request: Request<Ticket>,
    ) -> Result<Response<<Self as FlightService>::DoGetStream>, Status> {
        let principal = self.authenticate_metadata(request.metadata()).await?;
        let sql = self.resolve_statement_handle(&ticket.statement_handle)?;
        let plan = translate_cube_sql(&self.app, &sql).map_err(pg_err_to_status)?;
        let expected_schema = Arc::new(schema_for_plan(&plan));

        match plan {
            TranslatedPlan::Noop { .. } => encode_batches(expected_schema, Vec::new()),
            TranslatedPlan::StaticResult { columns, rows, .. } => {
                let schema = Arc::new(schema_from_pg_defs(&columns));
                let batch = static_rows_to_record_batch(schema.clone(), &columns, &rows)
                    .map_err(|e| Status::internal(e.to_string()))?;
                encode_batches(schema, vec![batch])
            }
            TranslatedPlan::CubeQuery {
                catalog,
                cube,
                mdx,
                limit,
                output_aliases: _,
                column_defs,
                order_by,
            } => {
                let model = self
                    .app
                    .model_for_catalog(Some(&catalog))
                    .ok_or_else(|| Status::not_found(format!("unknown catalog '{catalog}'")))?;
                let session = BTreeMap::new();
                let outcome = QueryRunner::new(&self.app)
                    .run_mdx(QueryRequest {
                        model: &model,
                        catalog_name: &catalog,
                        cube_hint: Some(&cube),
                        mdx: &mdx,
                        principal: &principal,
                        requested_role: None,
                        session: &session,
                    })
                    .await;

                match outcome {
                    Ok(out) => {
                        let req_id = out.request_id;
                        let res = out.value;
                        let pre_sort_limit = if order_by.is_empty() { limit } else { None };
                        let tabular = execute::batches_to_tabular(
                            cube.clone(),
                            &res.batches,
                            pre_sort_limit,
                            res.sql,
                        );
                        let mut rows = tabular.rows;
                        if !order_by.is_empty() {
                            sort_json_rows(&mut rows, &column_defs, &order_by);
                            if let Some(n) = limit {
                                rows.truncate(n);
                            }
                        }
                        let row_count = rows.len();
                        let schema = Arc::new(schema_from_pg_defs(&column_defs));
                        let batch = json_rows_to_record_batch(schema.clone(), &column_defs, &rows)
                            .map_err(|e| Status::internal(e.to_string()))?;

                        if let Some(d) = &self.dispatcher {
                            d.dispatch_and_persist(
                                SystemEvent::new(EventType::PgWireQueryExecuted, EventStatus::Ok)
                                    .actor(format!("flightsql:{}", principal.username))
                                    .target(format!("{catalog}.{cube}"))
                                    .request_id(req_id)
                                    .detail(format!("protocol=flight_sql rows={row_count}")),
                            )
                            .await;
                        }
                        encode_batches(schema, vec![batch])
                    }
                    Err(err) => {
                        let msg = err.error.to_string();
                        if let Some(d) = &self.dispatcher {
                            d.dispatch_and_persist(
                                SystemEvent::new(
                                    EventType::PgWireQueryExecuted,
                                    EventStatus::Error,
                                )
                                .actor(format!("flightsql:{}", principal.username))
                                .target(format!("{catalog}.{cube}"))
                                .request_id(err.request_id)
                                .detail(format!("protocol=flight_sql {msg}")),
                            )
                            .await;
                        }
                        Err(execute_err_to_status(err.error))
                    }
                }
            }
        }
    }
}

fn build_flight_info(
    descriptor: FlightDescriptor,
    schema: &Schema,
    ticket_bytes: Vec<u8>,
) -> Result<FlightInfo, Status> {
    let endpoint = FlightEndpoint::new().with_ticket(Ticket::new(ticket_bytes));
    FlightInfo::new()
        .with_descriptor(descriptor)
        .with_endpoint(endpoint)
        .try_with_schema(schema)
        .map_err(|e| Status::internal(format!("encode FlightInfo schema: {e}")))
}

fn encode_batches(
    schema: Arc<Schema>,
    batches: Vec<RecordBatch>,
) -> Result<Response<<RolapFlightSqlService as FlightService>::DoGetStream>, Status> {
    let input = stream::iter(batches.into_iter().map(Ok));
    let encoded = FlightDataEncoderBuilder::new()
        .with_schema(schema)
        .build(input)
        .map(|item| item.map_err(|e| Status::internal(e.to_string())));
    Ok(Response::new(Box::pin(encoded)))
}

fn catalogs_schema() -> Schema {
    Schema::new(vec![Field::new("catalog_name", DataType::Utf8, false)])
}

fn schemas_schema() -> Schema {
    Schema::new(vec![
        Field::new("catalog_name", DataType::Utf8, true),
        Field::new("db_schema_name", DataType::Utf8, false),
    ])
}

fn tables_schema() -> Schema {
    Schema::new(vec![
        Field::new("catalog_name", DataType::Utf8, true),
        Field::new("db_schema_name", DataType::Utf8, true),
        Field::new("table_name", DataType::Utf8, false),
        Field::new("table_type", DataType::Utf8, false),
    ])
}

fn table_types_schema() -> Schema {
    Schema::new(vec![Field::new("table_type", DataType::Utf8, false)])
}

fn build_sql_info_data() -> Result<arrow_flight::sql::metadata::SqlInfoData, Status> {
    let mut builder = SqlInfoDataBuilder::new();
    builder.append(SqlInfo::FlightSqlServerName, "OlapAssist Semantic Engine");
    builder.append(SqlInfo::FlightSqlServerVersion, env!("CARGO_PKG_VERSION"));
    builder.append(SqlInfo::FlightSqlServerArrowVersion, "57.0.0");
    builder.append(SqlInfo::FlightSqlServerReadOnly, true);
    builder
        .build()
        .map_err(|e| Status::internal(format!("build SqlInfo metadata: {e}")))
}

fn schema_for_plan(plan: &TranslatedPlan) -> Schema {
    match plan {
        TranslatedPlan::Noop { .. } => Schema::empty(),
        TranslatedPlan::StaticResult { columns, .. } => schema_from_pg_defs(columns),
        TranslatedPlan::CubeQuery { column_defs, .. } => schema_from_pg_defs(column_defs),
    }
}

fn schema_from_pg_defs(defs: &[PgColumnDef]) -> Schema {
    let fields: Vec<Field> = defs
        .iter()
        .map(|c| {
            let dt = match c.type_oid {
                16 => DataType::Boolean,
                20 | 23 => DataType::Int64,
                701 => DataType::Float64,
                _ => DataType::Utf8,
            };
            Field::new(&c.name, dt, true)
        })
        .collect();
    Schema::new(fields)
}

fn static_rows_to_record_batch(
    schema: Arc<Schema>,
    columns: &[PgColumnDef],
    rows: &[Vec<Option<String>>],
) -> anyhow::Result<RecordBatch> {
    let json_rows: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(i, cell)| match cell {
                    None => Value::Null,
                    Some(text) => match columns.get(i).map(|c| c.type_oid) {
                        Some(16) => Value::Bool(text.eq_ignore_ascii_case("true") || text == "t"),
                        Some(20 | 23) => text
                            .parse::<i64>()
                            .map(|n| Value::Number(n.into()))
                            .unwrap_or_else(|_| Value::String(text.clone())),
                        Some(701) => text
                            .parse::<f64>()
                            .ok()
                            .and_then(serde_json::Number::from_f64)
                            .map(Value::Number)
                            .unwrap_or_else(|| Value::String(text.clone())),
                        _ => Value::String(text.clone()),
                    },
                })
                .collect()
        })
        .collect();
    json_rows_to_record_batch(schema, columns, &json_rows)
}

fn json_rows_to_record_batch(
    schema: Arc<Schema>,
    columns: &[PgColumnDef],
    rows: &[Vec<Value>],
) -> anyhow::Result<RecordBatch> {
    let mut arrays: Vec<arrow::array::ArrayRef> = Vec::with_capacity(columns.len());
    for (col_idx, def) in columns.iter().enumerate() {
        match def.type_oid {
            16 => {
                let vals: Vec<Option<bool>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        Some(Value::Bool(b)) => Some(*b),
                        Some(Value::String(s)) => {
                            Some(s.eq_ignore_ascii_case("true") || s == "1")
                        }
                        _ => None,
                    })
                    .collect();
                arrays.push(Arc::new(BooleanArray::from(vals)));
            }
            20 | 23 => {
                let vals: Vec<Option<i64>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        Some(Value::Number(n)) => n
                            .as_i64()
                            .or_else(|| n.as_f64().map(|f| f as i64)),
                        Some(Value::String(s)) => s.parse::<i64>().ok(),
                        _ => None,
                    })
                    .collect();
                arrays.push(Arc::new(Int64Array::from(vals)));
            }
            701 => {
                let vals: Vec<Option<f64>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        Some(Value::Number(n)) => n.as_f64(),
                        Some(Value::String(s)) => s.parse::<f64>().ok(),
                        _ => None,
                    })
                    .collect();
                arrays.push(Arc::new(Float64Array::from(vals)));
            }
            _ => {
                let vals: Vec<Option<String>> = rows
                    .iter()
                    .map(|r| match r.get(col_idx) {
                        None | Some(Value::Null) => None,
                        Some(Value::String(s)) => Some(s.clone()),
                        Some(other) => Some(other.to_string()),
                    })
                    .collect();
                arrays.push(Arc::new(StringArray::from(vals)));
            }
        }
    }
    Ok(RecordBatch::try_new(schema, arrays)?)
}

fn sort_json_rows(rows: &mut [Vec<Value>], columns: &[PgColumnDef], order_by: &[OrderBySpec]) {
    let indices: Vec<(usize, bool)> = order_by
        .iter()
        .filter_map(|o| {
            columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(&o.column))
                .map(|idx| (idx, o.desc))
        })
        .collect();
    if indices.is_empty() {
        return;
    }
    rows.sort_by(|a, b| {
        for &(idx, desc) in &indices {
            let va = a.get(idx).unwrap_or(&Value::Null);
            let vb = b.get(idx).unwrap_or(&Value::Null);
            let ord = match (va, vb) {
                (Value::Null, Value::Null) => std::cmp::Ordering::Equal,
                (Value::Null, _) => std::cmp::Ordering::Greater,
                (_, Value::Null) => std::cmp::Ordering::Less,
                (Value::Number(x), Value::Number(y)) => {
                    let fx = x.as_f64().unwrap_or(0.0);
                    let fy = y.as_f64().unwrap_or(0.0);
                    fx.partial_cmp(&fy).unwrap_or(std::cmp::Ordering::Equal)
                }
                _ => va.to_string().cmp(&vb.to_string()),
            };
            if ord != std::cmp::Ordering::Equal {
                return if desc { ord.reverse() } else { ord };
            }
        }
        std::cmp::Ordering::Equal
    });
}

fn pg_err_to_status(err: PgError) -> Status {
    match err.code {
        "28P01" => Status::unauthenticated(err.message),
        "42501" => Status::permission_denied(err.message),
        "42P01" | "42703" => Status::not_found(err.message),
        "54000" => Status::resource_exhausted(err.message),
        "0A000" | "42601" => Status::invalid_argument(err.message),
        _ => Status::internal(err.message),
    }
}

fn execute_err_to_status(err: ExecuteError) -> Status {
    match err {
        ExecuteError::Resolve(m) if m.to_ascii_lowercase().contains("access denied") => {
            Status::permission_denied(m)
        }
        ExecuteError::Resolve(m) | ExecuteError::Parse(m) | ExecuteError::Lower(m) => {
            Status::invalid_argument(m)
        }
        ExecuteError::Governance(m) => Status::resource_exhausted(m),
        other => Status::internal(other.to_string()),
    }
}

fn sql_like_matches(pattern: &str, value: &str) -> bool {
    if pattern == "%" || pattern.is_empty() {
        return true;
    }
    if !pattern.contains('%') && !pattern.contains('_') {
        return value.eq_ignore_ascii_case(pattern);
    }
    let pat = pattern.trim_matches('%');
    value.to_ascii_lowercase().contains(&pat.to_ascii_lowercase())
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &b in input.as_bytes() {
        if b == b'=' {
            break;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | (val(b)? as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_flight::sql::client::FlightSqlServiceClient;
    use arrow_flight::utils::flight_data_to_batches;
    use rolap_connector::Capabilities;
    use rolap_semantic::SemanticModel;
    use std::sync::Mutex;
    use tonic::transport::Endpoint;

    struct StubAuth;

    #[async_trait::async_trait]
    impl FlightAuthenticator for StubAuth {
        fn authenticate_basic(&self, username: &str, password: &str) -> Option<UserPrincipal> {
            match (username, password) {
                ("alice", "alice-pw") => Some(UserPrincipal::with_role("alice", "USOnly")),
                ("noaccess", "pw") => Some(UserPrincipal::restricted("noaccess", Vec::new(), None)),
                _ => None,
            }
        }
        async fn authenticate_bearer(&self, token: &str) -> Option<UserPrincipal> {
            if token == "oidc-alice-jwt" {
                Some(
                    UserPrincipal::with_role("alice", "USOnly")
                        .with_session_attr("region", "US"),
                )
            } else {
                None
            }
        }
    }

    struct CaptureConnector(Arc<Mutex<Vec<String>>>);

    #[async_trait::async_trait]
    impl rolap_connector::DatabaseConnector for CaptureConnector {
        async fn execute(&self, sql: &str) -> Result<Vec<RecordBatch>, rolap_connector::Error> {
            self.0.lock().unwrap().push(sql.to_string());
            let schema = Arc::new(Schema::new(vec![
                Field::new("country", DataType::Utf8, true),
                Field::new("unit_sales", DataType::Float64, true),
            ]));
            Ok(vec![RecordBatch::try_new(
                schema,
                vec![
                    Arc::new(StringArray::from(vec!["USA"])),
                    Arc::new(Float64Array::from(vec![123.5])),
                ],
            )
            .unwrap()])
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                dialect_id: "clickhouse",
                ..Capabilities::default()
            }
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), rolap_connector::Error> {
            Ok(())
        }
    }

    const SAMPLE_YAML: &str = r#"
cube:
  name: Sales
  datasource: clickhouse
  fact_table: sales_fact
  grain: one row per order line
  measures:
    - name: Unit Sales
      column: unit_sales
      aggregation: sum
  dimensions:
    - name: Store
      hierarchies:
        - name: Store
          levels:
            - name: Country
              column: country
  roles:
    - name: USOnly
      row_security:
        dimension: Store
        predicate: "country = 'USA'"
"#;

    #[tokio::test]
    async fn flight_sql_authenticates_enforces_rls_and_streams_directquery_batches() {
        let model = SemanticModel::load_str(SAMPLE_YAML, "sales.yaml").unwrap();
        let captured_sql = Arc::new(Mutex::new(Vec::new()));
        let app = AppState::new(
            Arc::new(model),
            Arc::new(CaptureConnector(captured_sql.clone())),
        );
        let svc = RolapFlightSqlService::new(app, Arc::new(StubAuth), None);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let incoming = tokio_stream_from_listener(listener);
        tokio::spawn(async move {
            let _ = Server::builder()
                .add_service(svc.into_flight_server())
                .serve_with_incoming(incoming)
                .await;
        });

        let channel = Endpoint::from_shared(format!("http://{addr}"))
            .unwrap()
            .connect()
            .await
            .unwrap();
        let mut client = FlightSqlServiceClient::new(channel);

        // 1. Unauthenticated metadata call fails closed.
        let unauth = client.get_catalogs().await;
        assert!(unauth.is_err(), "unauthenticated Flight SQL call must fail");

        // 2. Basic handshake authorizes Alice and issues Bearer session token.
        let _ = client.handshake("alice", "alice-pw").await.unwrap();

        let tables_info = client
            .get_tables(CommandGetTables::default())
            .await
            .unwrap();
        let tables_ticket = tables_info.endpoint[0].ticket.clone().unwrap();
        let tables_stream = client.do_get(tables_ticket).await.unwrap();
        let tables_data: Vec<_> = tables_stream
            .map(|r| r.unwrap())
            .collect()
            .await;
        let tables_batches = flight_data_to_batches(&tables_data).unwrap();
        assert_eq!(tables_batches[0].num_rows(), 1);

        // 3. DirectQuery statement streams RecordBatch with ADR-0001 RLS injected in SQL.
        let info = client
            .execute(
                "SELECT Country, \"Unit Sales\" FROM Sales".to_string(),
                None,
            )
            .await
            .unwrap();
        let ticket = info.endpoint[0].ticket.clone().unwrap();
        let stream = client.do_get(ticket).await.unwrap();
        let flight_data: Vec<_> = stream.map(|r| r.unwrap()).collect().await;
        let batches = flight_data_to_batches(&flight_data).unwrap();
        assert_eq!(batches[0].num_rows(), 1);

        let sqls = captured_sql.lock().unwrap();
        assert!(
            sqls[0].contains("country = 'USA'"),
            "Flight SQL must enforce ADR-0001 RLS predicate: {}",
            sqls[0]
        );
    }

    fn tokio_stream_from_listener(
        listener: tokio::net::TcpListener,
    ) -> impl Stream<Item = Result<tokio::net::TcpStream, std::io::Error>> {
        stream::unfold(listener, |l| async move {
            match l.accept().await {
                Ok((s, _)) => Some((Ok(s), l)),
                Err(e) => Some((Err(e), l)),
            }
        })
    }
}
