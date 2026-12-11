//! Discover handler (Phase 3 Step 3.4).
//!
//! `MDSCHEMA_CUBES` / `MDSCHEMA_MEASURES` / `MDSCHEMA_DIMENSIONS` /
//! `MDSCHEMA_HIERARCHIES` / `MDSCHEMA_LEVELS` / `MDSCHEMA_MEMBERS` rowsets
//! served from [`SemanticModel`] — the catalog surface Excel browses before
//! it ever runs a query. Byte-shape follows the eMondrian oracle (see
//! `test-workspace/tests/xmla_compat.rs` Discover goldens): rowset XSD with
//! `sql:field` attributes, then `<row>` elements.
//!
//! Restrictions (`CUBE_NAME`, …) filter rows; unknown request types are
//! [`DiscoverError::UnknownRequestType`]. Cardinalities and timestamps are
//! not statically known from the schema — they are reported as 0 / omitted
//! (Excel does not depend on them for pivot construction; the live values
//! are eMondrian/Mondrian-internal state, not schema facts).

use arrow::array::{
    Array, Int16Array, Int32Array, Int64Array, LargeStringArray, StringArray, UInt16Array,
    UInt32Array, UInt64Array,
};
use rolap_cache::{CacheManager, CachedMemberList, MemberCacheKey};
use rolap_connector::{DatabaseConnector, Error};
use rolap_semantic::{Aggregation, Cube, SemanticModel};

/// Discover failures.
#[derive(Debug, thiserror::Error)]
pub enum DiscoverError {
    #[error("unknown Discover request type '{0}'")]
    UnknownRequestType(String),
    #[error("restriction '{0}' is not supported for this request type")]
    UnsupportedRestriction(String),
    #[error("connector error: {0}")]
    Connector(String),
}

impl From<Error> for DiscoverError {
    fn from(e: Error) -> Self {
        DiscoverError::Connector(e.to_string())
    }
}

/// The rowset schemas we serve (restriction: `CUBE_NAME` where the rowset
/// is cube-scoped).
pub const SUPPORTED: &[&str] = &[
    "MDSCHEMA_CUBES",
    "MDSCHEMA_MEASURES",
    "MDSCHEMA_DIMENSIONS",
    "MDSCHEMA_HIERARCHIES",
    "MDSCHEMA_LEVELS",
    "MDSCHEMA_MEMBERS",
    "MDSCHEMA_PROPERTIES",
    "MDSCHEMA_SETS",
    "MDSCHEMA_MEASUREGROUPS",
    "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
    "DISCOVER_LITERALS",
    // Excel's first call on every connection. Not cube-scoped, so it is answered
    // without consulting `cube`.
    "DISCOVER_PROPERTIES",
    "DISCOVER_DATASOURCES",
    // The Data Connection Wizard's database dropdown. Not cube-scoped either;
    // answering it with "unknown Discover request type" is what Excel reported
    // as "cannot obtain a list of databases from the specified data source".
    "MDSCHEMA_CATALOGS",
    // The spec's "what do you support" rowset: Excel reads it during the
    // wizard to decide which schema calls to make next, and a fault here
    // reads as "this server supports nothing".
    "DISCOVER_SCHEMA_ROWSETS",
    // The rest of the oracle's catalogue: MSOLAP reads the list
    // `DISCOVER_SCHEMA_ROWSETS` returns, decides from it which schema calls a
    // PivotTable build needs, and sends each of those by name. Advertising a
    // rowset we then fault on ends the connection, so every name here is
    // answered -- with data where we have it, with an honestly empty rowset
    // where we do not. The `DBSCHEMA_*`, `MDSCHEMA_ACTIONS`, `MDSCHEMA_KPIS`,
    // `MDSCHEMA_FUNCTIONS`, `DISCOVER_ENUMERATORS`, `DISCOVER_KEYWORDS` and
    // `DISCOVER_XML_METADATA` rowsets describe database objects, actions and
    // provider libraries this server does not have, so they are the empty ones.
    // See `advertised_rowsets_are_exactly_answerable_rowsets` for the test that
    // keeps the two halves in step.
    "DBSCHEMA_CATALOGS",
    "DBSCHEMA_COLUMNS",
    "DBSCHEMA_PROVIDER_TYPES",
    "DBSCHEMA_SCHEMATA",
    "DBSCHEMA_SOURCE_TABLES",
    "DBSCHEMA_TABLES",
    "DBSCHEMA_TABLES_INFO",
    "DISCOVER_ENUMERATORS",
    "DISCOVER_KEYWORDS",
    "DISCOVER_XML_METADATA",
    "MDSCHEMA_ACTIONS",
    "MDSCHEMA_FUNCTIONS",
    "MDSCHEMA_KPIS",
    // XMLA Tabular Level 3 (Power BI Desktop / Analysis Services Tabular).
    "DISCOVER_CSDL_METADATA",
    "TMSCHEMA_MODELS",
    "TMSCHEMA_TABLES",
    "TMSCHEMA_COLUMNS",
    "TMSCHEMA_MEASURES",
    "TMSCHEMA_HIERARCHIES",
    "TMSCHEMA_LEVELS",
    "TMSCHEMA_RELATIONSHIPS",
    "TMSCHEMA_ROLES",
    "TMSCHEMA_PARTITIONS",
];

/// Returns `true` when `request_type` is an Analysis Services Tabular Level 3
/// discovery request (`DISCOVER_CSDL_METADATA` or `TMSCHEMA_*`).
pub fn is_tabular_request(request_type: &str) -> bool {
    request_type == "DISCOVER_CSDL_METADATA" || request_type.starts_with("TMSCHEMA_")
}

/// The one catalog this server serves. It has to agree everywhere the name
/// appears (`MDSCHEMA_*` rowsets, `MDSCHEMA_CATALOGS`, the CATALOG_NAME
/// restriction), because Excel matches the wizard's selection against the
/// cube rowsets by this exact string.
const CATALOG_NAME: &str = "FoodMart";

/// Schemas of the cube-scoped rowsets, for a request that matches nothing
/// (an unknown `CATALOG_NAME` restriction): MSOLAP parses a schema-only
/// rowset fine, and that is what the spec prescribes for "no such catalog".
fn schema_only(request_type: &str) -> Option<String> {
    if let Some(xsd) = tabular_xsd(request_type) {
        return Some(xsd);
    }
    Some(
        match request_type {
            "MDSCHEMA_CUBES" => CUBES_XSD,
            "MDSCHEMA_MEASURES" => MEASURES_XSD,
            "MDSCHEMA_DIMENSIONS" => DIMENSIONS_XSD,
            "MDSCHEMA_HIERARCHIES" => HIERARCHIES_XSD,
            "MDSCHEMA_LEVELS" => LEVELS_XSD,
            "MDSCHEMA_MEMBERS" => MEMBERS_XSD,
            "MDSCHEMA_PROPERTIES" => PROPERTIES_MDS_XSD,
            "MDSCHEMA_SETS" => SETS_XSD,
            "MDSCHEMA_MEASUREGROUPS" => MEASUREGROUPS_XSD,
            _ => return None,
        }
        .to_string(),
    )
}

/// Build the rowset XML (inner `<root>` content) for `request_type`,
/// restricted by `restrictions` (name/value pairs), serving the single
/// default `"FoodMart"` catalog.
pub async fn rowset(
    model: &SemanticModel,
    connector: &dyn DatabaseConnector,
    request_type: &str,
    restrictions: &[(&str, &str)],
) -> Result<String, DiscoverError> {
    rowset_with_catalogs(model, &[CATALOG_NAME], connector, request_type, restrictions).await
}

/// Build the rowset XML for `request_type` against a caller-supplied list of
/// active catalogs (ADR-0017 multi-catalog support).
pub async fn rowset_with_catalogs(
    model: &SemanticModel,
    catalogs: &[&str],
    connector: &dyn DatabaseConnector,
    request_type: &str,
    restrictions: &[(&str, &str)],
) -> Result<String, DiscoverError> {
    rowset_with_catalogs_and_cache(
        model,
        catalogs,
        connector,
        request_type,
        restrictions,
        None,
        "",
    )
    .await
}

/// Build the rowset XML for `request_type` with optional L1 `MemberCacheKey` caching
/// scoped by `(catalog, cube, hierarchy, dialect::level, role)`.
pub async fn rowset_with_catalogs_and_cache(
    model: &SemanticModel,
    catalogs: &[&str],
    connector: &dyn DatabaseConnector,
    request_type: &str,
    restrictions: &[(&str, &str)],
    cache: Option<&CacheManager>,
    effective_role: &str,
) -> Result<String, DiscoverError> {
    let mut effective_catalogs: Vec<&str> = catalogs
        .iter()
        .copied()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if effective_catalogs.is_empty() {
        effective_catalogs.push(CATALOG_NAME);
    }
    let primary_catalog = effective_catalogs[0];

    // These two describe the server, not a cube, so they are answered before any
    // cube is resolved. Excel sends DISCOVER_PROPERTIES first on every
    // connection; rejecting it there aborted the whole connection.
    if request_type == "DISCOVER_PROPERTIES" {
        let wanted: Vec<&str> = restrictions
            .iter()
            .filter(|(k, _)| *k == "PropertyName")
            .map(|(_, v)| *v)
            .filter(|v| !v.is_empty())
            .collect();
        return Ok(root(
            PROPERTIES_XSD,
            properties_rows(&wanted, primary_catalog),
        ));
    }
    if request_type == "DISCOVER_DATASOURCES" {
        let rows: String = effective_catalogs
            .iter()
            .map(|cat| datastores_rows(cat))
            .collect();
        return Ok(root(DATASOURCES_XSD, rows));
    }
    if request_type == "MDSCHEMA_CATALOGS" {
        let filter_cat = restrictions
            .iter()
            .find(|(k, _)| *k == "CATALOG_NAME")
            .map(|(_, v)| *v);
        let rows: String = effective_catalogs
            .iter()
            .copied()
            .filter(|cat| filter_cat.is_none_or(|f| f == *cat))
            .map(catalogs_rows)
            .collect();
        return Ok(root(CATALOGS_XSD, rows));
    }
    if request_type == "DBSCHEMA_CATALOGS" {
        let filter_cat = restrictions
            .iter()
            .find(|(k, _)| *k == "CATALOG_NAME")
            .map(|(_, v)| *v);
        let rows: String = effective_catalogs
            .iter()
            .copied()
            .filter(|cat| filter_cat.is_none_or(|f| f == *cat))
            .map(db_schema_catalogs_rows_for)
            .collect();
        return Ok(root(&db_schema_catalogs_xsd(), rows));
    }
    if request_type == "DISCOVER_SCHEMA_ROWSETS" {
        return Ok(root(SCHEMA_ROWSETS_XSD, schema_rowsets_rows()));
    }
    if request_type == "DISCOVER_LITERALS" {
        return Ok(root(LITERALS_XSD, literals_rows()));
    }
    if request_type == "DISCOVER_XML_METADATA"
        && restrictions
            .iter()
            .any(|(k, _)| *k == "DatabaseID" || *k == "ObjectType")
    {
        if let Some(cube) = model.cubes().first() {
            let db_id = restrictions
                .iter()
                .find(|(k, _)| *k == "DatabaseID")
                .map(|(_, v)| *v)
                .filter(|v| !v.is_empty())
                .unwrap_or(primary_catalog);
            let mut out = String::new();
            out.push_str("<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:rowset\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:EX=\"urn:schemas-microsoft-com:xml-analysis:exception\">\n");
            let xsd = empty_rowset_schema("DISCOVER_XML_METADATA").expect("DISCOVER_XML_METADATA xsd");
            out.push_str(&xsd);
            tabular_xml_metadata_rows(&mut out, cube, db_id);
            out.push_str("</root>");
            return Ok(out);
        }
    }
    if let Some(xsd) = empty_rowset_schema(request_type) {
        return Ok(root(&xsd, String::new()));
    }
    let cube_name = restrictions
        .iter()
        .find(|(k, _)| *k == "CUBE_NAME")
        .map(|(_, v)| v.to_string());
    if let Some((_, catalog)) = restrictions.iter().find(|(k, _)| *k == "CATALOG_NAME") {
        if !effective_catalogs.contains(catalog) {
            let schema = schema_only(request_type)
                .ok_or_else(|| DiscoverError::UnknownRequestType(request_type.to_string()))?;
            return Ok(root(&schema, String::new()));
        }
    }
    // Sub-restrictions Excel sends per field when filling the pivot field
    // list. They narrow the rowset inside the single cube we serve, so the
    // unfiltered answer is the correct one: there is nothing to exclude, and
    // rejecting them would empty the field list for no gain.
    for (k, _) in restrictions {
        let known = matches!(
            *k,
            "CUBE_NAME"
                | "CATALOG_NAME"
                | "SCHEMA_NAME"
                | "DIMENSION_NAME"
                | "DIMENSION_UNIQUE_NAME"
                | "HIERARCHY_NAME"
                | "HIERARCHY_UNIQUE_NAME"
                | "LEVEL_NAME"
                | "LEVEL_UNIQUE_NAME"
                | "LEVEL_NUMBER"
                | "MEMBER_NAME"
                | "MEMBER_UNIQUE_NAME"
                | "MEMBER_CAPTION"
                | "TREE_OP"
                | "MEASURE_NAME"
                | "MEASURE_UNIQUE_NAME"
                | "MEASUREGROUP_NAME"
                | "SET_NAME"
                | "SCOPE"
                | "SET_CAPTION"
                | "PROPERTY_NAME"
                | "PROPERTY_TYPE"
                | "PROPERTY_CONTENT_TYPE"
                | "PROPERTY_ORIGIN"
                | "PROPERTY_VISIBILITY"
                | "CUBE_SOURCE"
                | "HIERARCHY_ORIGIN"
                | "HIERARCHY_VISIBILITY"
                | "LEVEL_ORIGIN"
                | "LEVEL_VISIBILITY"
                | "MEASURE_VISIBILITY"
                // The rest of what `DISCOVER_SCHEMA_ROWSETS` advertises. A
                // restriction the oracle advertises must be accepted rather than
                // refused: refusing one answers a rowset we just advertised with
                // a fault, and MSOLAP treats that as "this provider is unusable".
                | "CUBE_TYPE"
                | "BASE_CUBE_NAME"
                | "ORIGIN"
                | "MEMBER_TYPE"
                | "ACTION_NAME"
                | "COORDINATE"
                | "COORDINATE_TYPE"
                | "KPI_NAME"
                | "FUNCTION_NAME"
                | "INTERFACE_NAME"
                | "LIBRARY_NAME"
                | "DATA_TYPE"
                | "BEST_MATCH"
                | "TABLE_CATALOG"
                | "TABLE_SCHEMA"
                | "TABLE_NAME"
                | "TABLE_TYPE"
                | "COLUMN_NAME"
                | "SCHEMA_OWNER"
                | "PropertyName"
                | "EnumName"
                | "Keyword"
                | "LiteralName"
                | "SchemaName"
                | "DataSourceName"
                // XMLA Tabular Level 3 / DISCOVER_CSDL_METADATA / TMSCHEMA_*
                | "DATABASE_NAME"
                | "VERSION"
                | "ObjectType"
                | "DatabaseID"
                | "ID"
                | "Name"
                | "ModelID"
                | "TableID"
                | "ColumnID"
                | "MeasureID"
                | "HierarchyID"
                | "LevelID"
                | "RoleID"
                | "ExplicitName"
                | "InferredName"
        );
        if !known {
            return Err(DiscoverError::UnsupportedRestriction(k.to_string()));
        }
    }
    let cube: &Cube = match &cube_name {
        Some(name) => model
            .cube(name)
            .ok_or_else(|| DiscoverError::UnknownRequestType(name.clone()))?,
        None => model
            .cubes()
            .first()
            .ok_or_else(|| DiscoverError::UnknownRequestType("no cubes in model".to_string()))?,
    };
    let active_catalog = restrictions
        .iter()
        .find(|(k, _)| *k == "CATALOG_NAME")
        .map(|(_, v)| *v)
        .or_else(|| cube.catalog.as_deref())
        .unwrap_or(primary_catalog);
    let mut out = String::new();
    out.push_str("<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:rowset\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:EX=\"urn:schemas-microsoft-com:xml-analysis:exception\">\n");
    match request_type {
        "MDSCHEMA_CUBES" => cubes(&mut out, cube, active_catalog),
        "MDSCHEMA_MEASURES" => measures(&mut out, cube, active_catalog),
        "MDSCHEMA_DIMENSIONS" => dimensions(&mut out, cube, active_catalog),
        "MDSCHEMA_HIERARCHIES" => hierarchies(&mut out, cube, active_catalog),
        "MDSCHEMA_LEVELS" => levels(&mut out, cube, active_catalog),
        "MDSCHEMA_MEMBERS" => {
            members(
                &mut out,
                cube,
                active_catalog,
                restrictions,
                connector,
                cache,
                effective_role,
            )
            .await?
        }
        "MDSCHEMA_PROPERTIES" => member_properties(&mut out, restrictions),
        "MDSCHEMA_SETS" => sets(&mut out, cube),
        "MDSCHEMA_MEASUREGROUPS" => measure_groups(&mut out, cube, active_catalog),
        "MDSCHEMA_MEASUREGROUP_DIMENSIONS" => {
            measure_group_dimensions(&mut out, cube, active_catalog)
        }
        "DISCOVER_CSDL_METADATA" => csdl_metadata(&mut out, cube, active_catalog),
        "TMSCHEMA_MODELS" => tmschema_models(&mut out, cube),
        "TMSCHEMA_TABLES" => tmschema_tables(&mut out, cube),
        "TMSCHEMA_COLUMNS" => tmschema_columns(&mut out, cube),
        "TMSCHEMA_MEASURES" => tmschema_measures(&mut out, cube),
        "TMSCHEMA_HIERARCHIES" => tmschema_hierarchies(&mut out, cube),
        "TMSCHEMA_LEVELS" => tmschema_levels(&mut out, cube),
        "TMSCHEMA_RELATIONSHIPS" => tmschema_relationships(&mut out, cube),
        "TMSCHEMA_ROLES" => tmschema_roles(&mut out, cube),
        "TMSCHEMA_PARTITIONS" => tmschema_partitions(&mut out, cube),
        other => return Err(DiscoverError::UnknownRequestType(other.to_string())),
    }
    out.push_str("</root>");
    Ok(out)
}

/// Wrap already-built row XML in the rowset `<root>` element.
fn root(schema: &str, rows: String) -> String {
    format!(
        "<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:rowset\" \
xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
xmlns:EX=\"urn:schemas-microsoft-com:xml-analysis:exception\">\n{schema}{rows}</root>"
    )
}

/// Schema for the `DISCOVER_PROPERTIES` rowset.
///
/// Copied field-for-field from the eMondrian oracle's answer, because MSOLAP
/// validates this rowset strictly: every `sql:field` must equal its element
/// name, and `IsRequired` has to be declared `xsd:boolean` rather than the
/// `xsd:string` the other columns use.
const PROPERTIES_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="PropertyName" name="PropertyName" type="xsd:string"/>
    <xsd:element sql:field="PropertyDescription" name="PropertyDescription" type="xsd:string"/>
    <xsd:element sql:field="PropertyType" name="PropertyType" type="xsd:string"/>
    <xsd:element sql:field="PropertyAccessType" name="PropertyAccessType" type="xsd:string"/>
    <xsd:element sql:field="IsRequired" name="IsRequired" type="xsd:boolean"/>
    <xsd:element sql:field="Value" name="Value" type="xsd:string"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// One `DISCOVER_PROPERTIES` row: name, type, access, required, value.
type PropertyRow<'a> = (&'static str, &'static str, &'static str, bool, &'a str);

fn properties_rows(wanted: &[&str], primary_catalog: &str) -> String {
    let rows: &[PropertyRow<'_>] = &[
        (
            "Catalog",
            "The catalog (Analysis Services database) this session queries.",
            "string",
            false,
            primary_catalog,
        ),
        (
            "DataSourceInfo",
            "Provider-specific connection information for the data source.",
            "string",
            false,
            "",
        ),
        (
            "ProviderName",
            "The name of the provider serving this connection.",
            "string",
            false,
            "ROLAP XML for Analysis Provider",
        ),
        (
            "ProviderVersion",
            "The version of the provider serving this connection.",
            "string",
            false,
            env!("CARGO_PKG_VERSION"),
        ),
        (
            "MDXSupport",
            "The level of MDX support the provider offers.",
            "EnumString",
            false,
            "Core",
        ),
        (
            "Format",
            "The format of the result set the provider returns.",
            "EnumString",
            false,
            "Multidimensional",
        ),
        (
            "AxisFormat",
            "The axis format the provider uses.",
            "Enumeration",
            false,
            "TupleFormat",
        ),
        (
            "LocaleIdentifier",
            "The locale the provider formats values with.",
            "UnsignedInteger",
            false,
            "1033",
        ),
        (
            "Timeout",
            "The time limit for a query, in seconds.",
            "UnsignedInteger",
            false,
            "Undefined",
        ),
        (
            "UserName",
            "The user name the connection authenticated as.",
            "string",
            false,
            "",
        ),
        (
            "DbpropMsmdSubqueries",
            "An enumeration value that determines the behavior of subqueries.",
            "Integer",
            false,
            "1",
        ),
    ];
    let mut out = String::new();
    for (name, description, ty, required, value) in rows {
        // No restriction: report everything. A restriction naming one property
        // reports that one; a restriction naming several (what MSOLAP actually
        // sends) reports each of them, because the spec's restriction list is
        // "narrow to these names", not "narrow to the first name".
        if !wanted.is_empty() && !wanted.contains(name) {
            continue;
        }
        row_open(&mut out);
        field(&mut out, "PropertyName", name);
        field(&mut out, "PropertyDescription", description);
        field(&mut out, "PropertyType", ty);
        field(&mut out, "PropertyAccessType", "ReadWrite");
        field(
            &mut out,
            "IsRequired",
            if *required { "true" } else { "false" },
        );
        field(&mut out, "Value", value);
        out.push_str("</row>\n");
    }
    out
}

/// Schema for the `DISCOVER_DATASOURCES` rowset.
const DATASOURCES_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="DataSourceName" name="DataSourceName" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="DataSourceDescription" name="DataSourceDescription" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="URL" name="URL" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="DataSourceInfo" name="DataSourceInfo" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="ProviderName" name="ProviderName" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="ProviderType" name="ProviderType" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="AuthenticationMode" name="AuthenticationMode" type="xsd:string" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// Catalog enumeration, so a client can pick a data source.
///
/// The column set is the eMondrian oracle's, and the two columns this used to
/// omit are load-bearing: MSOLAP's own rowset store declares `ProviderType`
/// and `AuthenticationMode` as non-nullable, so a row without them is rejected
/// with "the schema of the store declared that a column never contain null
/// values but a null value specified" -- an error raised while the connection
/// is being opened, before any cube metadata is requested.
///
/// `ProviderType` is `MDP` (multidimensional: MDX over a cube, not tabular).
/// `AuthenticationMode` is `Authenticated`, not the oracle's
/// `Unauthenticated`: this server answers 401 with a Basic challenge, so a
/// client that believed no credentials were needed would retry in a storm.
fn datastores_rows(catalog: &str) -> String {
    let mut out = String::new();
    row_open(&mut out);
    field(&mut out, "DataSourceName", catalog);
    field(&mut out, "DataSourceDescription", "rolap-server catalog");
    field(&mut out, "URL", "/xmla");
    field(&mut out, "DataSourceInfo", "rolap");
    field(&mut out, "ProviderName", "MSOLAP");
    field(&mut out, "ProviderType", "MDP");
    field(&mut out, "AuthenticationMode", "Authenticated");
    out.push_str("</row>\n");
    out
}

/// Schema for the `MDSCHEMA_CATALOGS` rowset (the XMLA spec columns;
/// `ROLES`/`DATE_MODIFIED` are optional and omitted).
const CATALOGS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// Catalog rows. The `CATALOG_NAME`s have to match every place else the rowset
/// name appears (`MDSCHEMA_*`): Excel matches the wizard's selection against
/// the cubes rowset, so a different name here shows an empty cube list.
fn catalogs_rows(catalog: &str) -> String {
    let mut out = String::new();
    row_open(&mut out);
    field(&mut out, "CATALOG_NAME", catalog);
    field(&mut out, "DESCRIPTION", "rolap-server catalog");
    out.push_str("</row>\n");
    out
}

/// `DBSCHEMA_CATALOGS` fields, in the oracle's order, generated so every
/// `sql:field` equals its element name (the invariant MSOLAP validates).
fn db_schema_catalogs_xsd() -> String {
    // First column required, rest optional: the oracle declares
    // `DATE_MODIFIED` optional and this server omits it rather than inventing a
    // modification time it does not track.
    let mut columns = vec![
        ("CATALOG_NAME", "string"),
        ("DESCRIPTION", "string"),
        ("ROLES", "string"),
    ];
    columns.push(("DATE_MODIFIED", "dateTime"));
    build_xsd(&columns)
}

/// `DBSCHEMA_CATALOGS` rows: the one catalog this deployment serves.
///
/// `ROLES` is required by the oracle's schema and is emitted empty rather than
/// omitted -- an empty string is a legal `xsd:string`, where an absent required
/// column would make the rowset unparseable.
fn db_schema_catalogs_rows_for(catalog: &str) -> String {
    let mut out = String::new();
    row_open(&mut out);
    field(&mut out, "CATALOG_NAME", catalog);
    field(&mut out, "DESCRIPTION", "rolap-server catalog");
    field_opt(&mut out, "ROLES", Some(""));
    out.push_str("</row>\n");
    out
}

/// Schema for the `DISCOVER_SCHEMA_ROWSETS` rowset.
///
/// Copied from the eMondrian oracle's answer. MSOLAP's parser depends on this
/// exact shape: `SchemaGuid` typed by the registered `uuid` simple type, and
/// `Restrictions` as a *repeating* element with inline `Name`/`Type` children.
/// The previous version declared a flat `RestrictionsName` string plus a
/// `Restrictions` column typed `xsd:any`, which MSOLAP silently failed to read
/// -- so it never issued a single `MDSCHEMA_*` request afterwards.
const SCHEMA_ROWSETS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:simpleType name="uuid">
    <xsd:restriction base="xsd:string">
    <xsd:pattern value="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"/>
    </xsd:restriction>
    </xsd:simpleType>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="SchemaName" name="SchemaName" type="xsd:string"/>
    <xsd:element sql:field="SchemaGuid" name="SchemaGuid" type="uuid" minOccurs="0"/>
    <xsd:element sql:field="Restrictions" name="Restrictions" minOccurs="0" maxOccurs="unbounded">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="Name" type="xsd:string" sql:field="Name"/>
    <xsd:element name="Type" type="xsd:string" sql:field="Type"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:element sql:field="Description" name="Description" type="xsd:string"/>
    <xsd:element sql:field="RestrictionsMask" name="RestrictionsMask" type="xsd:unsignedLong" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// One advertised rowset: name, its registered OLE DB schema GUID, the
/// restrictions it honours, and a description.
/// (rowset name, SchemaGuid, [(restriction, `xsd:` type)], Description).
///
/// The type is carried per restriction, not looked up by name, because the
/// oracle types `CUBE_SOURCE` differently per rowset: `xsd:int` on
/// `MDSCHEMA_CUBES`, `xsd:unsignedShort` on `MDSCHEMA_HIERARCHIES` /
/// `MDSCHEMA_LEVELS` / `MDSCHEMA_MEASURES` / `MDSCHEMA_PROPERTIES`. A single
/// restriction-to-type map cannot express that, and an untyped (or wrongly
/// typed) restriction is enough for MSOLAP to stop walking the schema.
type SchemaRowset = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
);

/// The rowsets this server actually serves, in the oracle's order, with its
/// registered GUIDs, its full restriction lists and each restriction's `xsd:`
/// type.
///
/// `MDSCHEMA_CATALOGS` is deliberately absent: the oracle does not advertise a
/// rowset by that name (`DBSCHEMA_CATALOGS` is the standard one, for the same
/// information). Our `MDSCHEMA_CATALOGS` handler stays because Excel's Data
/// Connection Wizard asks for it by name regardless of what this rowset says.
///
/// The list is the contract: `advertised_rowsets_are_exactly_answerable_rowsets`
/// asserts it matches `SUPPORTED` exactly, in both directions. That test exists
/// because a shorter list is what broke the Excel pivot path -- MSOLAP read this
/// rowset once and, finding 13 of the 27 names it walks, ended the session
/// before asking for any cube metadata.
///
/// Source of truth for every entry below is
/// `docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md`, regenerated by
/// `scripts/oracle-rowset-capture.py`.
const SCHEMA_ROWSETS: &[SchemaRowset] = &[
    (
        "DBSCHEMA_CATALOGS",
        "C8B52211-5CF3-11CE-ADE5-00AA0044773D",
        &[("CATALOG_NAME", "string")],
        "Returns a list of the catalogs in the database.",
    ),
    (
        "DBSCHEMA_COLUMNS",
        "C8B52214-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("COLUMN_NAME", "string"),
        ],
        "Returns a list of the columns in the tables of the database.",
    ),
    (
        "DBSCHEMA_PROVIDER_TYPES",
        "C8B5222C-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("DATA_TYPE", "unsignedShort"),
            ("BEST_MATCH", "boolean"),
        ],
        "Returns a list of the provider data types.",
    ),
    (
        "DBSCHEMA_SCHEMATA",
        "c8b52225-5cf3-11ce-ade5-00aa0044773d",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("SCHEMA_OWNER", "string"),
        ],
        "Returns a list of the schemas in the database.",
    ),
    (
        "DBSCHEMA_SOURCE_TABLES",
        "8c3f5858-2742-4976-9d65-eb4d493c693e",
        &[
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("TABLE_TYPE", "string"),
        ],
        "Returns a list of the tables in the data source.",
    ),
    (
        "DBSCHEMA_TABLES",
        "C8B52229-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("TABLE_TYPE", "string"),
        ],
        "Returns a list of the tables in a catalog.",
    ),
    (
        "DBSCHEMA_TABLES_INFO",
        "c8b522e0-5cf3-11ce-ade5-00aa0044773d",
        &[
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("TABLE_TYPE", "string"),
        ],
        "Returns information about the tables in a catalog.",
    ),
    (
        "DISCOVER_DATASOURCES",
        "06C03D41-F66D-49F3-B1B8-987F7AF4CF18",
        &[
            ("DataSourceName", "string"),
            ("URL", "string"),
            ("ProviderName", "string"),
            ("ProviderType", "string"),
            ("AuthenticationMode", "string"),
        ],
        "Returns a list of XML for Analysis data sources available on the server or Web Service.",
    ),
    (
        "DISCOVER_ENUMERATORS",
        "55A9E78B-ACCB-45B4-95A6-94C5065617A7",
        &[("EnumName", "string")],
        "Returns a list of the enumerators supported by the provider.",
    ),
    (
        "DISCOVER_KEYWORDS",
        "1426C443-4CDD-4A40-8F45-572FAB9BBAA1",
        &[("Keyword", "string")],
        "Returns a list of the keywords reserved by the provider.",
    ),
    (
        "DISCOVER_LITERALS",
        "C3EF5ECB-0A07-4665-A140-B075722DBDC2",
        &[("LiteralName", "string")],
        "Returns information about literals supported by the provider.",
    ),
    (
        "DISCOVER_PROPERTIES",
        "4B40ADFB-8B09-4758-97BB-636E8AE97BCF",
        &[("PropertyName", "string")],
        "Returns a list of information and values about the requested properties that are supported by the specified data source provider.",
    ),
    (
        "DISCOVER_SCHEMA_ROWSETS",
        "EEA0302B-7922-4992-8991-0E605D0E5593",
        &[("SchemaName", "string")],
        "Returns the names, values, and other information of all supported RequestType enumeration values.",
    ),
    (
        "DISCOVER_XML_METADATA",
        "3444B255-171E-4CB9-AD98-19E57888A75F",
        &[
            ("ObjectType", "string"),
            ("DatabaseID", "string"),
        ],
        "Returns metadata about the XML for Analysis provider.",
    ),
    (
        "MDSCHEMA_ACTIONS",
        "A07CCD08-8148-11D0-87BB-00C04FC33942",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("ACTION_NAME", "string"),
            ("COORDINATE", "string"),
            ("COORDINATE_TYPE", "int"),
        ],
        "Returns information about the actions defined on a cube.",
    ),
    (
        "MDSCHEMA_CUBES",
        "C8B522D8-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("CUBE_TYPE", "string"),
            ("BASE_CUBE_NAME", "string"),
            ("CUBE_SOURCE", "int"),
        ],
        "Returns information about the cubes in a database.",
    ),
    (
        "MDSCHEMA_DIMENSIONS",
        "C8B522D9-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("DIMENSION_NAME", "string"),
            ("DIMENSION_UNIQUE_NAME", "string"),
        ],
        "Returns information about the dimensions of a cube.",
    ),
    (
        "MDSCHEMA_FUNCTIONS",
        "A07CCD07-8148-11D0-87BB-00C04FC33942",
        &[
            ("FUNCTION_NAME", "string"),
            ("ORIGIN", "int"),
            ("INTERFACE_NAME", "string"),
            ("LIBRARY_NAME", "string"),
        ],
        "Returns information about the functions available to a cube.",
    ),
    (
        "MDSCHEMA_HIERARCHIES",
        "C8B522DA-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("DIMENSION_UNIQUE_NAME", "string"),
            ("HIERARCHY_NAME", "string"),
            ("HIERARCHY_UNIQUE_NAME", "string"),
            ("HIERARCHY_ORIGIN", "unsignedShort"),
            ("CUBE_SOURCE", "unsignedShort"),
            ("HIERARCHY_VISIBILITY", "unsignedShort"),
        ],
        "Returns information about the hierarchies of a dimension.",
    ),
    (
        "MDSCHEMA_KPIS",
        "2AE44109-ED3D-4842-B16F-B694D1CB0E3F",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("KPI_NAME", "string"),
        ],
        "Returns information about the KPI's defined in a cube.",
    ),
    (
        "MDSCHEMA_LEVELS",
        "C8B522DB-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("DIMENSION_UNIQUE_NAME", "string"),
            ("HIERARCHY_UNIQUE_NAME", "string"),
            ("LEVEL_NAME", "string"),
            ("LEVEL_UNIQUE_NAME", "string"),
            ("LEVEL_ORIGIN", "unsignedShort"),
            ("CUBE_SOURCE", "unsignedShort"),
            ("LEVEL_VISIBILITY", "unsignedShort"),
        ],
        "Returns information about the levels of a hierarchy.",
    ),
    (
        "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
        "a07ccd33-8148-11d0-87bb-00c04fc33942",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("MEASUREGROUP_NAME", "string"),
            ("DIMENSION_UNIQUE_NAME", "string"),
        ],
        "Returns information about the dimensions of a measure group.",
    ),
    (
        "MDSCHEMA_MEASUREGROUPS",
        "E1625EBF-FA96-42FD-BEA6-DB90ADAFD96B",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("MEASUREGROUP_NAME", "string"),
        ],
        "Returns information about the measure groups of a cube.",
    ),
    (
        "MDSCHEMA_MEASURES",
        "C8B522DC-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("MEASURE_NAME", "string"),
            ("MEASURE_UNIQUE_NAME", "string"),
            ("MEASUREGROUP_NAME", "string"),
            ("CUBE_SOURCE", "unsignedShort"),
            ("MEASURE_VISIBILITY", "unsignedShort"),
        ],
        "Returns information about the measures of a cube.",
    ),
    (
        "MDSCHEMA_MEMBERS",
        "C8B522DE-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("DIMENSION_UNIQUE_NAME", "string"),
            ("HIERARCHY_UNIQUE_NAME", "string"),
            ("LEVEL_UNIQUE_NAME", "string"),
            ("LEVEL_NUMBER", "unsignedInt"),
            ("MEMBER_NAME", "string"),
            ("MEMBER_UNIQUE_NAME", "string"),
            ("MEMBER_TYPE", "int"),
            ("MEMBER_CAPTION", "string"),
            ("TREE_OP", "int"),
        ],
        "Returns information about the members of a dimension.",
    ),
    (
        "MDSCHEMA_PROPERTIES",
        "C8B522DD-5CF3-11CE-ADE5-00AA0044773D",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("DIMENSION_UNIQUE_NAME", "string"),
            ("HIERARCHY_UNIQUE_NAME", "string"),
            ("LEVEL_UNIQUE_NAME", "string"),
            ("MEMBER_UNIQUE_NAME", "string"),
            ("PROPERTY_NAME", "string"),
            ("PROPERTY_TYPE", "short"),
            ("PROPERTY_CONTENT_TYPE", "short"),
            ("PROPERTY_ORIGIN", "unsignedShort"),
            ("CUBE_SOURCE", "unsignedShort"),
            ("PROPERTY_VISIBILITY", "unsignedShort"),
        ],
        "Returns information about the member properties of a level.",
    ),
    (
        "MDSCHEMA_SETS",
        "A07CCD0B-8148-11D0-87BB-00C04FC33942",
        &[
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("SET_NAME", "string"),
            ("SCOPE", "int"),
            ("SET_CAPTION", "string"),
        ],
        "Returns information about the named sets defined in a cube.",
    ),
    (
        "DISCOVER_CSDL_METADATA",
        "28B0B2E2-9100-4E7C-8C35-2F8F37874201",
        &[
            ("CATALOG_NAME", "string"),
            ("VERSION", "string"),
        ],
        "Returns CSDL metadata with BI annotations for Tabular clients.",
    ),
    (
        "TMSCHEMA_MODELS",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00001",
        &[("ID", "unsignedLong"), ("Name", "string")],
        "Returns Tabular model objects.",
    ),
    (
        "TMSCHEMA_TABLES",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00002",
        &[
            ("ID", "unsignedLong"),
            ("ModelID", "unsignedLong"),
            ("Name", "string"),
        ],
        "Returns Tabular table objects.",
    ),
    (
        "TMSCHEMA_COLUMNS",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00003",
        &[
            ("ID", "unsignedLong"),
            ("TableID", "unsignedLong"),
            ("ExplicitName", "string"),
            ("InferredName", "string"),
        ],
        "Returns Tabular column objects.",
    ),
    (
        "TMSCHEMA_MEASURES",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00004",
        &[
            ("ID", "unsignedLong"),
            ("TableID", "unsignedLong"),
            ("Name", "string"),
        ],
        "Returns Tabular measure objects.",
    ),
    (
        "TMSCHEMA_HIERARCHIES",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00005",
        &[
            ("ID", "unsignedLong"),
            ("TableID", "unsignedLong"),
            ("Name", "string"),
        ],
        "Returns Tabular hierarchy objects.",
    ),
    (
        "TMSCHEMA_LEVELS",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00006",
        &[
            ("ID", "unsignedLong"),
            ("HierarchyID", "unsignedLong"),
            ("Name", "string"),
        ],
        "Returns Tabular hierarchy level objects.",
    ),
    (
        "TMSCHEMA_RELATIONSHIPS",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00007",
        &[
            ("ID", "unsignedLong"),
            ("ModelID", "unsignedLong"),
            ("Name", "string"),
        ],
        "Returns Tabular relationship objects.",
    ),
    (
        "TMSCHEMA_ROLES",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00008",
        &[
            ("ID", "unsignedLong"),
            ("ModelID", "unsignedLong"),
            ("Name", "string"),
        ],
        "Returns Tabular role objects.",
    ),
    (
        "TMSCHEMA_PARTITIONS",
        "C6A39B1D-F6A3-410C-9F37-7741D4C00009",
        &[
            ("ID", "unsignedLong"),
            ("TableID", "unsignedLong"),
            ("Name", "string"),
        ],
        "Returns Tabular partition objects.",
    ),
];

/// One row per rowset this server serves, advertising each restriction with
/// the oracle's `xsd:` type.
///
/// The type is not decoration: MSOLAP reads `DISCOVER_SCHEMA_ROWSETS` to decide
/// which schema calls to make and what it may narrow them with. When this list
/// said `xsd:string` for everything and advertised a third of the restrictions
/// the oracle does, MSOLAP stopped walking the schema right after this rowset
/// and the pivot cache was created with no fields at all -- which Excel
/// reported as `0x800A03EC` from `CreatePivotTable`, naming nothing.
fn schema_rowsets_rows() -> String {
    let mut out = String::new();
    for (name, guid, restrictions, description) in SCHEMA_ROWSETS {
        out.push_str("<row>\n");
        field(&mut out, "SchemaName", name);
        field(&mut out, "SchemaGuid", guid);
        for (restriction, restriction_type) in *restrictions {
            out.push_str("<Restrictions>");
            out.push_str(&format!(
                "<Name>{}</Name><Type>xsd:{}</Type>",
                esc(restriction),
                restriction_type
            ));
            out.push_str("</Restrictions>\n");
        }
        field(&mut out, "Description", description);
        out.push_str("</row>\n");
    }
    out
}

/// `MDSCHEMA_PROPERTIES`: the intrinsic member/cell property vocabulary.
///
/// These are OLE DB standard properties every provider reports, not cube
/// facts, so the list is fixed. Values are the oracle's: `PROPERTY_TYPE` 2 is
/// `MD_PROPERTY_TYPE_CELL`, and `DATA_TYPE` uses the OLE DB type codes
/// (`12` variant, `19` unsigned int, `3` int, `130` string, `1009` string).
///
/// The `PROPERTY_TYPE` restriction is honoured, not merely accepted: the
/// oracle answers this rowset only when the client restricts by property type,
/// and only for the type these rows carry. An unrestricted request, or one
/// with `PROPERTY_TYPE=1` (`MD_PROPERTY_TYPE_MEMBER`, which Excel sends once
/// per hierarchy while filling the pivot field list), is an **empty** rowset.
/// Returning the list anyway would hand a client that asked for member
/// properties a set of cell properties it cannot bind — the same class of
/// shape error as the cellset positional mismatches, one rowset over.
/// `HIERARCHY_UNIQUE_NAME` does *not* narrow it: the oracle answers 16 rows
/// for `[Time].[Time]` + type 2 as well, because the intrinsic properties are
/// not hierarchy-scoped.
const PROPERTIES_MDS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="HIERARCHY_UNIQUE_NAME" name="HIERARCHY_UNIQUE_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="LEVEL_UNIQUE_NAME" name="LEVEL_UNIQUE_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="MEMBER_UNIQUE_NAME" name="MEMBER_UNIQUE_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="PROPERTY_TYPE" name="PROPERTY_TYPE" type="xsd:short"/>
    <xsd:element sql:field="PROPERTY_NAME" name="PROPERTY_NAME" type="xsd:string"/>
    <xsd:element sql:field="PROPERTY_CAPTION" name="PROPERTY_CAPTION" type="xsd:string"/>
    <xsd:element sql:field="DATA_TYPE" name="DATA_TYPE" type="xsd:unsignedShort"/>
    <xsd:element sql:field="PROPERTY_CONTENT_TYPE" name="PROPERTY_CONTENT_TYPE" type="xsd:short" minOccurs="0"/>
    <xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="PROPERTY_ORIGIN" name="PROPERTY_ORIGIN" type="xsd:unsignedShort" minOccurs="0"/>
    <xsd:element sql:field="CUBE_SOURCE" name="CUBE_SOURCE" type="xsd:unsignedShort" minOccurs="0"/>
    <xsd:element sql:field="PROPERTY_VISIBILITY" name="PROPERTY_VISIBILITY" type="xsd:unsignedShort" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// `(property name, OLE DB data type)` for the intrinsic properties.
const MEMBER_PROPERTIES: &[(&str, &str)] = &[
    ("BACK_COLOR", "130"),
    ("CELL_EVALUATION_LIST", "130"),
    ("CELL_ORDINAL", "19"),
    ("FORE_COLOR", "130"),
    ("FONT_NAME", "130"),
    ("FONT_SIZE", "130"),
    ("FONT_FLAGS", "19"),
    ("FORMATTED_VALUE", "130"),
    ("FORMAT_STRING", "130"),
    ("NON_EMPTY_BEHAVIOR", "130"),
    ("SOLVE_ORDER", "3"),
    ("VALUE", "12"),
    ("DATATYPE", "130"),
    ("LANGUAGE", "19"),
    ("ACTION_TYPE", "1009"),
    ("UPDATEABLE", "19"),
];

fn member_properties(out: &mut String, restrictions: &[(&str, &str)]) {
    out.push_str(PROPERTIES_MDS_XSD);
    // Honour the `PROPERTY_TYPE` restriction like the oracle: answer the
    // intrinsic cell properties only when `PROPERTY_TYPE=2` (bitmask), and
    // otherwise an empty rowset. `HIERARCHY_UNIQUE_NAME` does not narrow it.
    let wanted = match restrictions.iter().find(|(k, _)| *k == "PROPERTY_TYPE") {
        Some((_, v)) => v,
        None => return,
    };
    let Ok(mask) = wanted.trim().parse::<u16>() else {
        return;
    };
    if mask & 2 == 0 {
        return;
    }
    for (name, data_type) in MEMBER_PROPERTIES {
        row_open(out);
        field(out, "PROPERTY_TYPE", "2");
        field(out, "PROPERTY_NAME", name);
        field(out, "PROPERTY_CAPTION", name);
        field(out, "DATA_TYPE", data_type);
        out.push_str("</row>\n");
    }
}

/// `MDSCHEMA_SETS`: named sets. This engine has none, so the rowset is empty;
/// it still has to exist and parse, because MSOLAP asks for it by name.
const SETS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string"/>
    <xsd:element sql:field="SET_NAME" name="SET_NAME" type="xsd:string"/>
    <xsd:element sql:field="SCOPE" name="SCOPE" type="xsd:int"/>
    <xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="EXPRESSION" name="EXPRESSION" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="DIMENSIONS" name="DIMENSIONS" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="SET_CAPTION" name="SET_CAPTION" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="SET_DISPLAY_FOLDER" name="SET_DISPLAY_FOLDER" type="xsd:string" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

fn sets(out: &mut String, _cube: &Cube) {
    out.push_str(SETS_XSD);
}

/// `MDSCHEMA_MEASUREGROUPS`: every measure in this engine reads the cube's
/// fact table, so each cube has exactly one measure group, named after it.
const MEASUREGROUPS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="MEASUREGROUP_NAME" name="MEASUREGROUP_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="IS_WRITE_ENABLED" name="IS_WRITE_ENABLED" type="xsd:boolean" minOccurs="0"/>
    <xsd:element sql:field="MEASUREGROUP_CAPTION" name="MEASUREGROUP_CAPTION" type="xsd:string" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

fn measure_groups(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(MEASUREGROUPS_XSD);
    row_open(out);
    field(out, "CATALOG_NAME", catalog);
    field(out, "SCHEMA_NAME", catalog);
    field(out, "CUBE_NAME", &cube.name);
    field(out, "MEASUREGROUP_NAME", &cube.name);
    field_opt(out, "DESCRIPTION", None);
    field(out, "IS_WRITE_ENABLED", "false");
    field(out, "MEASUREGROUP_CAPTION", &cube.name);
    out.push_str("</row>\n");
}

/// `MDSCHEMA_MEASUREGROUP_DIMENSIONS`: which dimensions this cube's measure
/// group relates to.
fn measure_group_dimensions(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(&build_xsd(&[
        ("CATALOG_NAME", "string"),
        ("SCHEMA_NAME", "string"),
        ("CUBE_NAME", "string"),
        ("MEASUREGROUP_NAME", "string"),
        ("MEASUREGROUP_CARDINALITY", "string"),
        ("DIMENSION_UNIQUE_NAME", "string"),
        ("DIMENSION_CARDINALITY", "string"),
        ("DIMENSION_IS_VISIBLE", "boolean"),
        ("DIMENSION_IS_FACT_DIMENSION", "boolean"),
        ("DIMENSION_PATH", "string"),
        ("DIMENSION_GRANULARITY", "string"),
    ]));
    let dimension = |out: &mut String, unique_name: &str, fact: bool| {
        row_open(out);
        field(out, "CATALOG_NAME", catalog);
        field(out, "SCHEMA_NAME", catalog);
        field(out, "CUBE_NAME", &cube.name);
        field(out, "MEASUREGROUP_NAME", &cube.name);
        field(out, "MEASUREGROUP_CARDINALITY", "ONE");
        field(out, "DIMENSION_UNIQUE_NAME", unique_name);
        field(out, "DIMENSION_CARDINALITY", "MANY");
        field(out, "DIMENSION_IS_VISIBLE", "true");
        field(
            out,
            "DIMENSION_IS_FACT_DIMENSION",
            if fact { "1" } else { "0" },
        );
        field(out, "DIMENSION_PATH", "");
        field(out, "DIMENSION_GRANULARITY", "");
        out.push_str("</row>\n");
    };
    // Measures first, the same order `MDSCHEMA_DIMENSIONS` reports.
    dimension(&mut *out, "[Measures]", false);
    for d in &cube.dimensions {
        dimension(&mut *out, &format!("[{}]", d.name), false);
    }
}

// ── XMLA Tabular Level 3 (DISCOVER_CSDL_METADATA + TMSCHEMA_* + XML_METADATA) ─

const FACT_TABLE_ID: usize = 100;
const DIM_TABLE_BASE_ID: usize = 200;

const CSDL_COLS: &[(&str, &str)] = &[("METADATA", "string")];
const TM_MODELS_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("Name", "string"),
    ("Description", "string"),
    ("DefaultMode", "int"),
    ("Culture", "string"),
    ("Collation", "string"),
];
const TM_TABLES_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("ModelID", "unsignedLong"),
    ("Name", "string"),
    ("DataCategory", "string"),
    ("Description", "string"),
    ("IsHidden", "boolean"),
];
const TM_COLUMNS_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("TableID", "unsignedLong"),
    ("ExplicitName", "string"),
    ("InferredName", "string"),
    ("ExplicitDataType", "int"),
    ("InferredDataType", "int"),
    ("SourceColumn", "string"),
    ("IsHidden", "boolean"),
    ("Type", "int"),
];
const TM_MEASURES_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("TableID", "unsignedLong"),
    ("Name", "string"),
    ("DataType", "int"),
    ("Expression", "string"),
    ("FormatString", "string"),
    ("IsHidden", "boolean"),
    ("DisplayFolder", "string"),
];
const TM_HIERARCHIES_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("TableID", "unsignedLong"),
    ("Name", "string"),
    ("IsHidden", "boolean"),
];
const TM_LEVELS_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("HierarchyID", "unsignedLong"),
    ("Ordinal", "int"),
    ("Name", "string"),
    ("ColumnID", "unsignedLong"),
];
const TM_RELATIONSHIPS_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("ModelID", "unsignedLong"),
    ("Name", "string"),
    ("IsActive", "boolean"),
    ("Type", "int"),
    ("FromTableID", "unsignedLong"),
    ("FromColumnID", "unsignedLong"),
    ("ToTableID", "unsignedLong"),
    ("ToColumnID", "unsignedLong"),
    ("CrossFilteringBehavior", "int"),
];
const TM_ROLES_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("ModelID", "unsignedLong"),
    ("Name", "string"),
    ("Description", "string"),
    ("ModelPermission", "int"),
];
const TM_PARTITIONS_COLS: &[(&str, &str)] = &[
    ("ID", "unsignedLong"),
    ("TableID", "unsignedLong"),
    ("Name", "string"),
    ("Mode", "int"),
    ("Type", "int"),
    ("QueryDefinition", "string"),
];

fn tabular_xsd(request_type: &str) -> Option<String> {
    let cols = match request_type {
        "DISCOVER_CSDL_METADATA" => CSDL_COLS,
        "TMSCHEMA_MODELS" => TM_MODELS_COLS,
        "TMSCHEMA_TABLES" => TM_TABLES_COLS,
        "TMSCHEMA_COLUMNS" => TM_COLUMNS_COLS,
        "TMSCHEMA_MEASURES" => TM_MEASURES_COLS,
        "TMSCHEMA_HIERARCHIES" => TM_HIERARCHIES_COLS,
        "TMSCHEMA_LEVELS" => TM_LEVELS_COLS,
        "TMSCHEMA_RELATIONSHIPS" => TM_RELATIONSHIPS_COLS,
        "TMSCHEMA_ROLES" => TM_ROLES_COLS,
        "TMSCHEMA_PARTITIONS" => TM_PARTITIONS_COLS,
        _ => return None,
    };
    Some(build_xsd(cols))
}

fn sanitize_csdl_id(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if out.is_empty() || out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert(0, 'T');
    }
    out
}

fn tabular_xml_metadata_rows(out: &mut String, cube: &Cube, database_id: &str) {
    let model_xml = format!(
        "<Database xmlns=\"http://schemas.microsoft.com/analysisservices/2003/engine\">\
<ID>{}</ID><Name>{}</Name><CompatibilityLevel>1500</CompatibilityLevel>\
<Model><Name>{}</Name><DefaultMode>DirectQuery</DefaultMode></Model></Database>",
        esc(database_id),
        esc(database_id),
        esc(&cube.name)
    );
    row_open(out);
    field(out, "METADATA_TYPE", "Database");
    field(out, "METADATA", &model_xml);
    out.push_str("</row>\n");
}

fn csdl_metadata(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(&build_xsd(CSDL_COLS));
    let ns = sanitize_csdl_id(catalog);
    let fact_id = sanitize_csdl_id(&cube.name);

    let mut csdl = String::with_capacity(4096);
    csdl.push_str(&format!(
        "<Schema Namespace=\"{ns}\" Alias=\"Self\" \
xmlns:bi=\"http://schemas.microsoft.com/sqlbi/2010/10/edm/bi\" \
xmlns=\"http://schemas.microsoft.com/ado/2008/09/edm\">\n"
    ));
    csdl.push_str(&format!(
        "<EntityContainer Name=\"{ns}\" bi:CompareOptions=\"IgnoreCase\">\n"
    ));
    csdl.push_str(&format!(
        "<EntitySet Name=\"{fact_id}\" EntityType=\"Self.{fact_id}\"><bi:EntitySet Caption=\"{}\"/></EntitySet>\n",
        esc(&cube.name)
    ));
    for dim in &cube.dimensions {
        let did = sanitize_csdl_id(&dim.name);
        csdl.push_str(&format!(
            "<EntitySet Name=\"{did}\" EntityType=\"Self.{did}\"><bi:EntitySet Caption=\"{}\"/></EntitySet>\n",
            esc(&dim.name)
        ));
    }
    csdl.push_str("</EntityContainer>\n");

    // Fact EntityType with Measures & join FK properties.
    csdl.push_str(&format!("<EntityType Name=\"{fact_id}\">\n<Key><PropertyRef Name=\"RowNumber\"/></Key>\n"));
    csdl.push_str("<Property Name=\"RowNumber\" Type=\"Int64\" Nullable=\"false\"/>\n");
    for m in &cube.measures {
        let mid = sanitize_csdl_id(&m.name);
        let vis = if m.hidden { " Hidden=\"true\"" } else { "" };
        csdl.push_str(&format!(
            "<Property Name=\"{mid}\" Type=\"Double\"><bi:Measure Caption=\"{}\"{vis}/></Property>\n",
            esc(&m.name)
        ));
    }
    csdl.push_str(&format!("<bi:EntityType Caption=\"{}\"/>\n</EntityType>\n", esc(&cube.name)));

    // Dimension EntityTypes with levels & hierarchies.
    for dim in &cube.dimensions {
        let did = sanitize_csdl_id(&dim.name);
        let levels_slice = dim.hierarchies.first().map(|h| h.levels.as_slice()).unwrap_or(&[]);
        let key_name = levels_slice
            .first()
            .map(|l| sanitize_csdl_id(&l.name))
            .unwrap_or_else(|| "Key".to_string());
        csdl.push_str(&format!(
            "<EntityType Name=\"{did}\">\n<Key><PropertyRef Name=\"{key_name}\"/></Key>\n"
        ));
        if levels_slice.is_empty() {
            csdl.push_str("<Property Name=\"Key\" Type=\"String\" Nullable=\"false\"/>\n");
        } else {
            for lvl in levels_slice {
                let lid = sanitize_csdl_id(&lvl.name);
                let ty = if lvl.time_part.is_some() { "Int32" } else { "String" };
                csdl.push_str(&format!(
                    "<Property Name=\"{lid}\" Type=\"{ty}\"><bi:Property Caption=\"{}\"/></Property>\n",
                    esc(&lvl.name)
                ));
            }
        }
        for h in &dim.hierarchies {
            let hid = sanitize_csdl_id(&h.name);
            csdl.push_str(&format!("<bi:Hierarchy Name=\"{hid}\" Caption=\"{}\">\n", esc(&h.name)));
            for lvl in &h.levels {
                let lid = sanitize_csdl_id(&lvl.name);
                csdl.push_str(&format!("<bi:Level Name=\"{lid}\" Caption=\"{}\"><bi:Source><bi:PropertyRef Name=\"{lid}\"/></bi:Source></bi:Level>\n", esc(&lvl.name)));
            }
            csdl.push_str("</bi:Hierarchy>\n");
        }
        csdl.push_str(&format!("<bi:EntityType Caption=\"{}\"/>\n</EntityType>\n", esc(&dim.name)));
    }
    csdl.push_str("</Schema>");

    row_open(out);
    field(out, "METADATA", &csdl);
    out.push_str("</row>\n");
}

fn tmschema_models(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_MODELS_COLS));
    row_open(out);
    field(out, "ID", "1");
    field(out, "Name", &cube.name);
    field_opt(out, "Description", cube.description.as_deref());
    field(out, "DefaultMode", "1");
    field(out, "Culture", "en-US");
    field(out, "Collation", "Latin1_General_CI_AS");
    out.push_str("</row>\n");
}

fn tmschema_tables(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_TABLES_COLS));
    row_open(out);
    field(out, "ID", &FACT_TABLE_ID.to_string());
    field(out, "ModelID", "1");
    field(out, "Name", &cube.name);
    field(out, "DataCategory", "Regular");
    field_opt(out, "Description", cube.description.as_deref());
    field(out, "IsHidden", "false");
    out.push_str("</row>\n");

    for (idx, dim) in cube.dimensions.iter().enumerate() {
        row_open(out);
        field(out, "ID", &(DIM_TABLE_BASE_ID + idx).to_string());
        field(out, "ModelID", "1");
        field(out, "Name", &dim.name);
        field(out, "DataCategory", if dim.is_calendar { "Time" } else { "Regular" });
        field_opt(out, "Description", None);
        field(out, "IsHidden", "false");
        out.push_str("</row>\n");
    }
}

fn tmschema_columns(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_COLUMNS_COLS));
    let mut col_id: usize = 1000;
    // Fact table RowNumber + FK columns.
    row_open(out);
    field(out, "ID", &col_id.to_string());
    field(out, "TableID", &FACT_TABLE_ID.to_string());
    field(out, "ExplicitName", "RowNumber");
    field(out, "InferredName", "RowNumber");
    field(out, "ExplicitDataType", "6");
    field(out, "InferredDataType", "6");
    field(out, "SourceColumn", "RowNumber");
    field(out, "IsHidden", "true");
    field(out, "Type", "3");
    out.push_str("</row>\n");
    col_id += 1;

    for (dim_idx, dim) in cube.dimensions.iter().enumerate() {
        let tid = DIM_TABLE_BASE_ID + dim_idx;
        for h in &dim.hierarchies {
            for lvl in &h.levels {
                let dt = if lvl.time_part.is_some() { "6" } else { "2" };
                row_open(out);
                field(out, "ID", &col_id.to_string());
                field(out, "TableID", &tid.to_string());
                field(out, "ExplicitName", &lvl.name);
                field(out, "InferredName", &lvl.name);
                field(out, "ExplicitDataType", dt);
                field(out, "InferredDataType", dt);
                field(out, "SourceColumn", &lvl.column);
                field(out, "IsHidden", "false");
                field(out, "Type", "1");
                out.push_str("</row>\n");
                col_id += 1;
            }
        }
    }
}

fn tmschema_measures(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_MEASURES_COLS));
    for (idx, m) in cube.measures.iter().enumerate() {
        let expr = m
            .expression
            .clone()
            .unwrap_or_else(|| {
                let col = m.column.as_deref().unwrap_or(&m.name);
                let agg = match m.aggregation {
                    Some(Aggregation::Count) => "COUNT",
                    Some(Aggregation::CountDistinct) => "DISTINCTCOUNT",
                    Some(Aggregation::Min) => "MIN",
                    Some(Aggregation::Max) => "MAX",
                    Some(Aggregation::Avg) => "AVERAGE",
                    _ => "SUM",
                };
                format!("{agg}({}[{col}])", cube.name)
            });
        row_open(out);
        field(out, "ID", &(2000 + idx).to_string());
        field(out, "TableID", &FACT_TABLE_ID.to_string());
        field(out, "Name", &m.name);
        field(out, "DataType", "8");
        field(out, "Expression", &expr);
        field(out, "FormatString", m.format_string.as_deref().unwrap_or("#,##0.##"));
        field(out, "IsHidden", if m.hidden { "true" } else { "false" });
        field_opt(out, "DisplayFolder", m.folder.as_deref());
        out.push_str("</row>\n");
    }
}

fn tmschema_hierarchies(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_HIERARCHIES_COLS));
    let mut hid: usize = 3000;
    for (dim_idx, dim) in cube.dimensions.iter().enumerate() {
        let tid = DIM_TABLE_BASE_ID + dim_idx;
        for h in &dim.hierarchies {
            row_open(out);
            field(out, "ID", &hid.to_string());
            field(out, "TableID", &tid.to_string());
            field(out, "Name", &h.name);
            field(out, "IsHidden", "false");
            out.push_str("</row>\n");
            hid += 1;
        }
    }
}

fn tmschema_levels(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_LEVELS_COLS));
    let mut hid: usize = 3000;
    let mut col_id: usize = 1001;
    let mut lid: usize = 4000;
    for dim in &cube.dimensions {
        for h in &dim.hierarchies {
            for (ordinal, lvl) in h.levels.iter().enumerate() {
                row_open(out);
                field(out, "ID", &lid.to_string());
                field(out, "HierarchyID", &hid.to_string());
                field(out, "Ordinal", &ordinal.to_string());
                field(out, "Name", &lvl.name);
                field(out, "ColumnID", &col_id.to_string());
                out.push_str("</row>\n");
                lid += 1;
                col_id += 1;
            }
            hid += 1;
        }
    }
}

fn tmschema_relationships(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_RELATIONSHIPS_COLS));
    let mut rid: usize = 5000;
    let mut first_col_offset: usize = 1001;
    for (dim_idx, dim) in cube.dimensions.iter().enumerate() {
        let level_count: usize = dim.hierarchies.iter().map(|h| h.levels.len()).sum();
        if dim.join.is_some() {
            let dim_tid = DIM_TABLE_BASE_ID + dim_idx;
            row_open(out);
            field(out, "ID", &rid.to_string());
            field(out, "ModelID", "1");
            field(out, "Name", &format!("{}_{}", cube.name, dim.name));
            field(out, "IsActive", "true");
            field(out, "Type", "1");
            field(out, "FromTableID", &FACT_TABLE_ID.to_string());
            field(out, "FromColumnID", "1000");
            field(out, "ToTableID", &dim_tid.to_string());
            field(out, "ToColumnID", &first_col_offset.to_string());
            field(out, "CrossFilteringBehavior", "1");
            out.push_str("</row>\n");
            rid += 1;
        }
        first_col_offset += level_count;
    }
}

fn tmschema_roles(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_ROLES_COLS));
    for (idx, role) in cube.roles.iter().enumerate() {
        row_open(out);
        field(out, "ID", &(6000 + idx).to_string());
        field(out, "ModelID", "1");
        field(out, "Name", &role.name);
        field_opt(out, "Description", role.description.as_deref());
        field(out, "ModelPermission", "2");
        out.push_str("</row>\n");
    }
}

fn tmschema_partitions(out: &mut String, cube: &Cube) {
    out.push_str(&build_xsd(TM_PARTITIONS_COLS));
    row_open(out);
    field(out, "ID", "7000");
    field(out, "TableID", &FACT_TABLE_ID.to_string());
    field(out, "Name", &cube.fact_table);
    field(out, "Mode", "1");
    field(out, "Type", "1");
    field(out, "QueryDefinition", &format!("SELECT * FROM {}", cube.fact_table));
    out.push_str("</row>\n");

    for (idx, dim) in cube.dimensions.iter().enumerate() {
        let tid = DIM_TABLE_BASE_ID + idx;
        let tbl = dim.effective_table(&cube.fact_table);
        row_open(out);
        field(out, "ID", &(7001 + idx).to_string());
        field(out, "TableID", &tid.to_string());
        field(out, "Name", tbl);
        field(out, "Mode", "1");
        field(out, "Type", "1");
        field(out, "QueryDefinition", &format!("SELECT * FROM {tbl}"));
        out.push_str("</row>\n");
    }
}

/// Build a rowset `<xsd:schema>` from a column table.
///
/// The first column is required and the rest optional, so a rowset can gain
/// columns later without breaking a client that only reads the ones it knows.
/// Every `sql:field` is equal to the element name, which is the invariant MSOLAP
/// validates (see `PROPERTIES_XSD`'s note) -- the earlier invented
/// `RestrictionsName`/`xsd:any` shape is why it never sent a single
/// `MDSCHEMA_*` request.
fn build_xsd(columns: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(
        "<xsd:schema xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
xmlns=\"urn:schemas-microsoft-com:xml-analysis:rowset\" \
xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
xmlns:sql=\"urn:schemas-microsoft-com:xml-sql\" \
targetNamespace=\"urn:schemas-microsoft-com:xml-analysis:rowset\" \
elementFormDefault=\"qualified\">\n",
    );
    out.push_str(
        "<xsd:element name=\"root\">\n<xsd:complexType>\n<xsd:sequence>\n\
<xsd:element name=\"row\" type=\"row\" minOccurs=\"0\" maxOccurs=\"unbounded\"/>\n\
</xsd:sequence>\n</xsd:complexType>\n</xsd:element>\n",
    );
    out.push_str("<xsd:complexType name=\"row\">\n<xsd:sequence>\n");
    for (index, (name, ty)) in columns.iter().enumerate() {
        let min = if index == 0 { "" } else { " minOccurs=\"0\"" };
        out.push_str(&format!(
            "<xsd:element sql:field=\"{name}\" name=\"{name}\" type=\"xsd:{ty}\"{min}/>\n"
        ));
    }
    out.push_str("</xsd:sequence>\n</xsd:complexType>\n</xsd:schema>\n");
    out
}

/// Schema (or "supported, not answerable here") for each server-side rowset.
///
/// The distinction matters and is deliberate: a rowset this server *has* is
/// advertised elsewhere and answers with rows; a rowset in this table is
/// advertised, answered, and empty, because the information it would carry —
/// database tables, provider function libraries, actions, KPIs — does not exist
/// in this server. Returning "unknown Discover request type" for a rowset we
/// advertise is what ends an Excel connection.
fn empty_rowset_schema(request_type: &str) -> Option<String> {
    let columns: Vec<(&str, &str)> = match request_type {
        "DBSCHEMA_COLUMNS" => vec![
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("COLUMN_NAME", "string"),
            ("COLUMN_GUID", "string"),
            ("COLUMN_PROPID", "unsignedInt"),
            ("ORDINAL_POSITION", "unsignedInt"),
            ("COLUMN_HASDEFAULT", "boolean"),
            ("COLUMN_DEFAULT", "string"),
            ("COLUMN_FLAGS", "unsignedInt"),
            ("IS_NULLABLE", "boolean"),
            ("DATA_TYPE", "unsignedShort"),
            ("TYPE_GUID", "string"),
            ("CHARACTER_MAXIMUM_LENGTH", "unsignedInt"),
            ("CHARACTER_OCTET_LENGTH", "unsignedInt"),
            ("NUMERIC_PRECISION", "unsignedShort"),
            ("NUMERIC_SCALE", "short"),
            ("DATETIME_PRECISION", "unsignedInt"),
            ("CHARACTER_SET_CATALOG", "string"),
            ("CHARACTER_SET_SCHEMA", "string"),
            ("CHARACTER_SET_NAME", "string"),
            ("COLLATION_CATALOG", "string"),
            ("COLLATION_SCHEMA", "string"),
            ("COLLATION_NAME", "string"),
            ("DOMAIN_CATALOG", "string"),
            ("DOMAIN_SCHEMA", "string"),
            ("DOMAIN_NAME", "string"),
            ("DESCRIPTION", "string"),
        ],
        "DBSCHEMA_PROVIDER_TYPES" => vec![
            ("DATA_TYPE", "unsignedShort"),
            ("BEST_MATCH", "boolean"),
            ("TYPE_NAME", "string"),
            ("IS_LONG", "boolean"),
            ("IS_NULLABLE", "boolean"),
            ("TYPE_GUID", "string"),
        ],
        "DBSCHEMA_SCHEMATA" => vec![
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("SCHEMA_OWNER", "string"),
        ],
        "DBSCHEMA_SOURCE_TABLES" => vec![
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("TABLE_TYPE", "string"),
        ],
        "DBSCHEMA_TABLES" => vec![
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("TABLE_TYPE", "string"),
            ("TABLE_GUID", "string"),
            ("DESCRIPTION", "string"),
            // Served so the column set matches the oracle. The rowset itself is
            // empty (this server has no relational tables to enumerate), but an
            // omitted column is still a null in a client's store.
            ("TABLE_PROPID", "unsignedInt"),
            ("DATE_CREATED", "dateTime"),
            ("DATE_MODIFIED", "dateTime"),
        ],
        "DBSCHEMA_TABLES_INFO" => vec![
            ("TABLE_CATALOG", "string"),
            ("TABLE_SCHEMA", "string"),
            ("TABLE_NAME", "string"),
            ("TABLE_TYPE", "string"),
            ("TABLE_OLAP_TYPE", "unsignedInt"),
        ],
        "DISCOVER_ENUMERATORS" => vec![("EnumName", "string")],
        "DISCOVER_KEYWORDS" => vec![("Keyword", "string")],
        "DISCOVER_XML_METADATA" => vec![("METADATA_TYPE", "string"), ("METADATA", "string")],
        "MDSCHEMA_ACTIONS" => vec![
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("ACTION_NAME", "string"),
            ("ACTION_CAPTION", "string"),
            ("COORDINATE", "string"),
            ("COORDINATE_TYPE", "string"),
        ],
        "MDSCHEMA_FUNCTIONS" => vec![
            ("FUNCTION_NAME", "string"),
            ("DESCRIPTION", "string"),
            ("PARAMETER_LIST", "string"),
        ],
        "MDSCHEMA_KPIS" => vec![
            ("CATALOG_NAME", "string"),
            ("SCHEMA_NAME", "string"),
            ("CUBE_NAME", "string"),
            ("KPI_NAME", "string"),
        ],
        _ => return None,
    };
    Some(build_xsd(&columns))
}

/// `DISCOVER_LITERALS`: how this server quotes identifiers. The values are the
/// OLE DB `DBLITERAL_*` set, which is what MSOLAP uses to decide where to put
/// brackets when it builds an MDX statement.
const LITERALS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="LiteralName" name="LiteralName" type="xsd:string"/>
    <xsd:element sql:field="LiteralValue" name="LiteralValue" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="LiteralInvalidChars" name="LiteralInvalidChars" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="LiteralInvalidStartingChars" name="LiteralInvalidStartingChars" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="LiteralMaxLength" name="LiteralMaxLength" type="xsd:int" minOccurs="0"/>
    <xsd:element sql:field="LiteralNameEnumValue" name="LiteralNameEnumValue" type="xsd:int" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// `(name, value, invalid chars, invalid starting chars, max length, enum)`.
/// `None` means the element is omitted, as the oracle does.
type Literal = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
    Option<i32>,
    i32,
);

const LITERALS: &[Literal] = &[
    (
        "DBLITERAL_CATALOG_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(24),
        2,
    ),
    (
        "DBLITERAL_CATALOG_SEPARATOR",
        Some("."),
        None,
        None,
        Some(0),
        3,
    ),
    (
        "DBLITERAL_COLUMN_ALIAS",
        None,
        Some("'\"[]"),
        Some("0123456789"),
        Some(-1),
        5,
    ),
    (
        "DBLITERAL_COLUMN_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        6,
    ),
    (
        "DBLITERAL_CORRELATION_NAME",
        None,
        Some("'\"[]"),
        Some("0123456789"),
        Some(-1),
        7,
    ),
    (
        "DBLITERAL_CUBE_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        21,
    ),
    (
        "DBLITERAL_DIMENSION_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        22,
    ),
    (
        "DBLITERAL_HIERARCHY_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        23,
    ),
    (
        "DBLITERAL_LEVEL_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        24,
    ),
    (
        "DBLITERAL_MEMBER_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        25,
    ),
    (
        "DBLITERAL_PROCEDURE_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        14,
    ),
    (
        "DBLITERAL_PROPERTY_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        26,
    ),
    ("DBLITERAL_QUOTE", Some("["), None, None, Some(-1), 15),
    (
        "DBLITERAL_QUOTE_SUFFIX",
        Some("]"),
        None,
        None,
        Some(-1),
        28,
    ),
    (
        "DBLITERAL_TABLE_NAME",
        None,
        Some("."),
        Some("0123456789"),
        Some(-1),
        17,
    ),
    ("DBLITERAL_TEXT_COMMAND", None, None, None, Some(-1), 18),
    ("DBLITERAL_USER_NAME", None, None, None, Some(0), 19),
];

fn literals_rows() -> String {
    let mut out = String::new();
    for (name, value, invalid, invalid_start, max_len, enum_value) in LITERALS {
        row_open(&mut out);
        field(&mut out, "LiteralName", name);
        if let Some(v) = value {
            field(&mut out, "LiteralValue", v);
        }
        if let Some(v) = invalid {
            field(&mut out, "LiteralInvalidChars", v);
        }
        if let Some(v) = invalid_start {
            field(&mut out, "LiteralInvalidStartingChars", v);
        }
        if let Some(v) = max_len {
            field(&mut out, "LiteralMaxLength", &v.to_string());
        }
        field(&mut out, "LiteralNameEnumValue", &enum_value.to_string());
        out.push_str("</row>\n");
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn row_open(out: &mut String) {
    out.push_str("<row>\n");
}

fn field(out: &mut String, name: &str, value: &str) {
    out.push_str(&format!("<{name}>{}</{name}>\n", esc(value)));
}

fn field_opt(out: &mut String, name: &str, value: Option<&str>) {
    match value {
        Some(v) => field(out, name, v),
        None => out.push_str(&format!("<{name}/>\n")),
    }
}

fn cubes(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(CUBES_XSD);
    row_open(out);
    field(out, "CATALOG_NAME", catalog);
    field(out, "SCHEMA_NAME", catalog);
    field(out, "CUBE_NAME", &cube.name);
    field(out, "CUBE_TYPE", "CUBE");
    field_opt(out, "DESCRIPTION", cube.description.as_deref());
    field(out, "IS_DRILLTHROUGH_ENABLED", "true");
    field(out, "IS_LINKABLE", "false");
    field(out, "IS_WRITE_ENABLED", "false");
    field(out, "IS_SQL_ENABLED", "false");
    field(out, "CUBE_CAPTION", &cube.name);
    field(out, "CUBE_SOURCE", "1");
    out.push_str("</row>\n");
}

fn measures(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(MEASURES_XSD);
    for m in &cube.measures {
        row_open(out);
        field(out, "CATALOG_NAME", catalog);
        field(out, "SCHEMA_NAME", catalog);
        field(out, "CUBE_NAME", &cube.name);
        field(out, "MEASURE_NAME", &m.name);
        field(
            out,
            "MEASURE_UNIQUE_NAME",
            &format!("[Measures].[{}]", m.name),
        );
        field(out, "MEASURE_CAPTION", &m.name);
        // 1 = sum, 0 = distinct count (matches eMondrian's aggregator ints).
        let agg = match m.aggregation {
            Some(Aggregation::Sum) => "1",
            Some(Aggregation::CountDistinct) | Some(Aggregation::Count) => "0",
            _ => "1",
        };
        field(out, "MEASURE_AGGREGATOR", agg);
        field(out, "DATA_TYPE", "5");
        let is_visible = if m.hidden { "false" } else { "true" };
        field(out, "MEASURE_IS_VISIBLE", is_visible);
        field(out, "MEASUREGROUP_NAME", &cube.name);
        field(
            out,
            "MEASURE_DISPLAY_FOLDER",
            m.folder.as_deref().unwrap_or(""),
        );
        field_opt(out, "DEFAULT_FORMAT_STRING", m.format_string.as_deref());
        field(out, "CUBE_SOURCE", "1");
        field(out, "MEASURE_VISIBILITY", if m.hidden { "2" } else { "1" });
        out.push_str("</row>\n");
    }
}

fn dimensions(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(DIMENSIONS_XSD);
    let mut ordinal = 0u32;
    // Measures dimension first (eMondrian convention: ordinal 0).
    row_open(out);
    field(out, "CATALOG_NAME", catalog);
    field(out, "SCHEMA_NAME", catalog);
    field(out, "CUBE_NAME", &cube.name);
    field(out, "DIMENSION_NAME", "Measures");
    field(out, "DIMENSION_UNIQUE_NAME", "[Measures]");
    field(out, "DIMENSION_CAPTION", "Measures");
    field(out, "DIMENSION_ORDINAL", "0");
    field(out, "DIMENSION_TYPE", "2");
    // Non-zero like the oracle. MSOLAP only uses this for sizing; it must not
    // depend on a live COUNT, so the level count stands in for the member count.
    field(
        out,
        "DIMENSION_CARDINALITY",
        &cube.measures.len().to_string(),
    );
    field(out, "DEFAULT_HIERARCHY", "[Measures]");
    field_opt(out, "DESCRIPTION", None);
    field(out, "IS_VIRTUAL", "false");
    field(out, "IS_READWRITE", "false");
    field(out, "DIMENSION_UNIQUE_SETTINGS", "0");
    field(out, "DIMENSION_IS_VISIBLE", "true");
    out.push_str("</row>\n");
    for d in &cube.dimensions {
        ordinal += 1;
        row_open(out);
        field(out, "CATALOG_NAME", catalog);
        field(out, "SCHEMA_NAME", catalog);
        field(out, "CUBE_NAME", &cube.name);
        field(out, "DIMENSION_NAME", &d.name);
        field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", d.name));
        field(out, "DIMENSION_CAPTION", &d.name);
        field(out, "DIMENSION_ORDINAL", &ordinal.to_string());
        field(out, "DIMENSION_TYPE", "3");
        field(
            out,
            "DIMENSION_CARDINALITY",
            &(d.hierarchies.first().map_or(1, |h| h.levels.len() + 1)).to_string(),
        );
        field(out, "DEFAULT_HIERARCHY", &format!("[{}]", d.name));
        field_opt(out, "DESCRIPTION", None);
        field(out, "IS_VIRTUAL", "false");
        field(out, "IS_READWRITE", "false");
        field(out, "DIMENSION_UNIQUE_SETTINGS", "0");
        field(out, "DIMENSION_IS_VISIBLE", "true");
        out.push_str("</row>\n");
    }
}

/// Unique name of a dimension's hierarchy, in the shape the eMondrian oracle
/// serves: the *default* (first) hierarchy collapses to the dimension's unique
/// name (`[Product]`), and only a second hierarchy keeps the two-segment form
/// (`[Product].[Other]`).
///
/// This is the join key every other rowset uses. `MDSCHEMA_DIMENSIONS`
/// advertises `DEFAULT_HIERARCHY = [Product]`; if the hierarchies rowset names
/// it `[Product].[Product]` instead, MSOLAP cannot resolve the dimension's
/// default hierarchy and renders the dimension with **no members** — even
/// though `MDSCHEMA_MEMBERS` serves rows. Power Query never asks for members in
/// that state, which is why it showed values but no Product/Time members.
fn hierarchy_unique_name(dimension: &str, hierarchy: &str, index: usize) -> String {
    if index == 0 {
        format!("[{dimension}]")
    } else {
        format!("[{dimension}].[{hierarchy}]")
    }
}

/// The `(All)` member's caption comes from
/// [`rolap_semantic::Dimension::all_member_name`] so the member rowset and the
/// cellset cannot drift apart: MSOLAP joins a member to its hierarchy by unique
/// name, so `[Product].[All Products]` in one answer and `[Product].[All
/// Product]` in another reads as "the dimension has no members".
fn hierarchies(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(HIERARCHIES_XSD);

    row_open(out);
    field(out, "CATALOG_NAME", catalog);
    field(out, "SCHEMA_NAME", catalog);
    field(out, "CUBE_NAME", &cube.name);
    field(out, "DIMENSION_UNIQUE_NAME", "[Measures]");
    field(out, "HIERARCHY_NAME", "Measures");
    field(out, "HIERARCHY_UNIQUE_NAME", "[Measures]");
    field(out, "HIERARCHY_CAPTION", "Measures");
    field(out, "DIMENSION_TYPE", "2");
    field(
        out,
        "HIERARCHY_CARDINALITY",
        &cube.measures.len().to_string(),
    );
    if let Some(measure) = cube.measures.first() {
        field(
            out,
            "DEFAULT_MEMBER",
            &format!("[Measures].[{}]", measure.name),
        );
    }
    field_opt(out, "DESCRIPTION", None);
    field(out, "STRUCTURE", "0");
    field(out, "IS_VIRTUAL", "false");
    field(out, "IS_READWRITE", "false");
    field(out, "DIMENSION_UNIQUE_SETTINGS", "0");
    field(out, "DIMENSION_IS_VISIBLE", "true");
    field(out, "HIERARCHY_ORDINAL", "0");
    field(out, "DIMENSION_IS_SHARED", "true");
    field(out, "HIERARCHY_IS_VISIBLE", "true");
    field(out, "HIERARCHY_ORIGIN", "6");
    field(out, "HIERARCHY_DISPLAY_FOLDER", "");
    field(out, "CUBE_SOURCE", "1");
    field(out, "HIERARCHY_VISIBILITY", "1");
    field(out, "PARENT_CHILD", "false");
    out.push_str("</row>\n");

    for (ordinal, d) in cube.dimensions.iter().enumerate() {
        for (index, h) in d.hierarchies.iter().enumerate() {
            let unique = hierarchy_unique_name(&d.name, &h.name, index);
            let all_member = format!("[{}].[{}]", d.name, d.all_member_name());
            row_open(out);
            field(out, "CATALOG_NAME", catalog);
            field(out, "SCHEMA_NAME", catalog);
            field(out, "CUBE_NAME", &cube.name);
            field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", d.name));
            field(out, "HIERARCHY_NAME", &h.name);
            field(out, "HIERARCHY_UNIQUE_NAME", &unique);
            field(out, "HIERARCHY_CAPTION", &h.name);
            field(out, "DIMENSION_TYPE", "3");
            field(
                out,
                "HIERARCHY_CARDINALITY",
                &(h.levels.len() + 1).to_string(),
            );
            field(out, "DEFAULT_MEMBER", &all_member);
            field(out, "ALL_MEMBER", &all_member);
            field_opt(out, "DESCRIPTION", None);
            field(out, "STRUCTURE", "0");
            field(out, "IS_VIRTUAL", "false");
            field(out, "IS_READWRITE", "false");
            field(out, "DIMENSION_UNIQUE_SETTINGS", "0");
            field(out, "DIMENSION_IS_VISIBLE", "true");
            field(out, "HIERARCHY_ORDINAL", &(ordinal + 1).to_string());
            field(out, "DIMENSION_IS_SHARED", "true");
            field(out, "HIERARCHY_IS_VISIBLE", "true");
            field(out, "HIERARCHY_ORIGIN", "1");
            field(out, "HIERARCHY_DISPLAY_FOLDER", "");
            field(out, "CUBE_SOURCE", "1");
            field(out, "HIERARCHY_VISIBILITY", "1");
            field(out, "PARENT_CHILD", "false");
            out.push_str("</row>\n");
        }
    }
}

fn levels(out: &mut String, cube: &Cube, catalog: &str) {
    out.push_str(LEVELS_XSD);

    // The Measures level the oracle serves as `[Measures].[MeasuresLevel]`.
    row_open(out);
    field(out, "CATALOG_NAME", catalog);
    field(out, "SCHEMA_NAME", catalog);
    field(out, "CUBE_NAME", &cube.name);
    field(out, "DIMENSION_UNIQUE_NAME", "[Measures]");
    field(out, "HIERARCHY_UNIQUE_NAME", "[Measures]");
    field(out, "LEVEL_NAME", "MeasuresLevel");
    field(out, "LEVEL_UNIQUE_NAME", "[Measures].[MeasuresLevel]");
    field(out, "LEVEL_CAPTION", "MeasuresLevel");
    field(out, "LEVEL_NUMBER", "0");
    field(out, "LEVEL_CARDINALITY", &cube.measures.len().to_string());
    field(out, "LEVEL_TYPE", "0");
    field(out, "CUSTOM_ROLLUP_SETTINGS", "0");
    field(out, "LEVEL_UNIQUE_SETTINGS", "0");
    field(out, "LEVEL_IS_VISIBLE", "true");
    field_opt(out, "DESCRIPTION", None);
    field(out, "LEVEL_ORIGIN", "0");
    field(out, "CUBE_SOURCE", "1");
    field(out, "LEVEL_VISIBILITY", "1");
    out.push_str("</row>\n");

    for d in &cube.dimensions {
        for (index, h) in d.hierarchies.iter().enumerate() {
            let unique = hierarchy_unique_name(&d.name, &h.name, index);
            row_open(out);
            field(out, "CATALOG_NAME", catalog);
            field(out, "SCHEMA_NAME", catalog);
            field(out, "CUBE_NAME", &cube.name);
            field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", d.name));
            field(out, "HIERARCHY_UNIQUE_NAME", &unique);
            field(out, "LEVEL_NAME", "(All)");
            field(out, "LEVEL_UNIQUE_NAME", &format!("{unique}.[(All)]"));
            field(out, "LEVEL_CAPTION", "(All)");
            field(out, "LEVEL_NUMBER", "0");
            field(out, "LEVEL_CARDINALITY", "1");
            field(out, "LEVEL_TYPE", "1");
            field(out, "CUSTOM_ROLLUP_SETTINGS", "0");
            field(out, "LEVEL_UNIQUE_SETTINGS", "0");
            field(out, "LEVEL_IS_VISIBLE", "true");
            field_opt(out, "DESCRIPTION", None);
            field(out, "LEVEL_ORIGIN", "0");
            field(out, "CUBE_SOURCE", "1");
            field(out, "LEVEL_VISIBILITY", "1");
            out.push_str("</row>\n");
            for (i, l) in h.levels.iter().enumerate() {
                row_open(out);
                field(out, "CATALOG_NAME", catalog);
                field(out, "SCHEMA_NAME", catalog);
                field(out, "CUBE_NAME", &cube.name);
                field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", d.name));
                field(out, "HIERARCHY_UNIQUE_NAME", &unique);
                field(out, "LEVEL_NAME", &l.name);
                field(out, "LEVEL_UNIQUE_NAME", &format!("{unique}.[{}]", l.name));
                field(out, "LEVEL_CAPTION", &l.name);
                field(out, "LEVEL_NUMBER", &(i + 1).to_string());
                field(out, "LEVEL_CARDINALITY", &(h.levels.len() + 1).to_string());
                field(out, "LEVEL_TYPE", "0");
                field(out, "CUSTOM_ROLLUP_SETTINGS", "0");
                field(out, "LEVEL_UNIQUE_SETTINGS", "0");
                field(out, "LEVEL_IS_VISIBLE", "true");
                field_opt(out, "DESCRIPTION", None);
                field(out, "LEVEL_ORIGIN", "0");
                field(out, "CUBE_SOURCE", "1");
                field(out, "LEVEL_VISIBILITY", "1");
                out.push_str("</row>\n");
            }
        }
    }
}

async fn members(
    out: &mut String,
    cube: &Cube,
    catalog: &str,
    restrictions: &[(&str, &str)],
    connector: &dyn DatabaseConnector,
    cache: Option<&CacheManager>,
    effective_role: &str,
) -> Result<(), DiscoverError> {
    out.push_str(MEMBERS_XSD);

    let dimension_name = restrictions
        .iter()
        .find(|(k, _)| *k == "DIMENSION_NAME")
        .map(|(_, v)| *v);

    match dimension_name {
        Some(dim_name) => {
            let dimension = cube.dimensions.iter().find(|d| d.name == dim_name);
            if let Some(dim) = dimension {
                if let Some(hierarchy) = dim.hierarchies.first() {
                    if let Some(level) = hierarchy.levels.first() {
                        let mkey = MemberCacheKey {
                            catalog: catalog.to_string(),
                            cube: cube.name.clone(),
                            hierarchy: hierarchy.name.clone(),
                            level: format!("{}::{}", connector.name(), level.name),
                            role: effective_role.to_string(),
                        };
                        let values: Vec<String> = if let Some(cached) =
                            cache.and_then(|c| c.get_members(&mkey))
                        {
                            cached.members
                        } else {
                            let table_ref = dim.effective_table(&cube.fact_table);
                            let col_expr = match (level.time_part, connector.name()) {
                                (Some(rolap_semantic::TimePart::Year), "clickhouse") => {
                                    format!("toYear({})", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Quarter), "clickhouse") => {
                                    format!("concat('Q', toString(toQuarter({})))", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Month), "clickhouse") => {
                                    format!("formatDateTime({}, '%Y-%m')", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Day), "clickhouse") => {
                                    format!("formatDateTime({}, '%Y-%m-%d')", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Year), "duckdb") => {
                                    format!("CAST(EXTRACT(YEAR FROM {}) AS INTEGER)", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Quarter), "duckdb") => {
                                    format!(
                                        "concat('Q', CAST(EXTRACT(QUARTER FROM {}) AS VARCHAR))",
                                        level.column
                                    )
                                }
                                (Some(rolap_semantic::TimePart::Month), "duckdb") => {
                                    format!("strftime({}, '%Y-%m')", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Day), "duckdb") => {
                                    format!("strftime({}, '%Y-%m-%d')", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Year), _) => {
                                    format!("YEAR({})", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Quarter), _) => {
                                    format!("CONCAT('Q', QUARTER({}))", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Month), _) => {
                                    format!("DATE_FORMAT({}, '%Y-%m')", level.column)
                                }
                                (Some(rolap_semantic::TimePart::Day), _) => {
                                    format!("DATE_FORMAT({}, '%Y-%m-%d')", level.column)
                                }
                                (None, _) => level.column.clone(),
                            };
                            let sql = format!("SELECT DISTINCT {col_expr} FROM {table_ref}");
                            let batches: Vec<arrow::record_batch::RecordBatch> = connector
                                .execute(&sql)
                                .await
                                .map_err(|e| DiscoverError::Connector(e.to_string()))?;
                            let mut collected = Vec::new();
                            for batch in &batches {
                                let column = batch.column(0);
                                let rows = column.len();
                                for r in 0..rows {
                                    let value = read_string(column, r);
                                    if !value.is_empty() {
                                        collected.push(value);
                                    }
                                }
                            }
                            if let Some(c) = cache {
                                c.put_members(
                                    mkey,
                                    CachedMemberList {
                                        members: collected.clone(),
                                    },
                                );
                            }
                            collected
                        };
                        let children = values.len();
                        let unique = hierarchy_unique_name(&dim.name, &hierarchy.name, 0);
                        let all_name = dim.all_member_name();
                        row_open(out);
                        field(out, "CATALOG_NAME", catalog);
                        field(out, "SCHEMA_NAME", catalog);
                        field(out, "CUBE_NAME", &cube.name);
                        field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", dim.name));
                        field(out, "HIERARCHY_UNIQUE_NAME", &unique);
                        field(out, "LEVEL_UNIQUE_NAME", &format!("{unique}.[(All)]"));
                        field(out, "LEVEL_NUMBER", "0");
                        field(out, "MEMBER_ORDINAL", "0");
                        field(out, "MEMBER_NAME", &all_name);
                        field(
                            out,
                            "MEMBER_UNIQUE_NAME",
                            &format!("[{}].[{}]", dim.name, all_name),
                        );
                        field(out, "MEMBER_TYPE", "2");
                        field(out, "MEMBER_CAPTION", &all_name);
                        field(out, "CHILDREN_CARDINALITY", &children.to_string());
                        field(out, "PARENT_LEVEL", "0");
                        field(out, "PARENT_COUNT", "0");
                        field(out, "DEPTH", "0");
                        out.push_str("</row>\n");
                        for (idx, value) in values.iter().enumerate() {
                            let ordinal = (idx + 1) as u32;
                            row_open(out);
                            field(out, "CATALOG_NAME", catalog);
                            field(out, "SCHEMA_NAME", catalog);
                            field(out, "CUBE_NAME", &cube.name);
                            field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", dim.name));
                            field(out, "HIERARCHY_UNIQUE_NAME", &unique);
                            field(
                                out,
                                "LEVEL_UNIQUE_NAME",
                                &format!("{unique}.[{}]", level.name),
                            );
                            field(out, "LEVEL_NUMBER", "1");
                            field(out, "MEMBER_ORDINAL", &ordinal.to_string());
                            field(out, "MEMBER_NAME", value);
                            field(
                                out,
                                "MEMBER_UNIQUE_NAME",
                                &format!("[{}].[{}]", dim.name, value),
                            );
                            field(out, "MEMBER_TYPE", "1");
                            field(out, "MEMBER_CAPTION", value);
                            field(out, "CHILDREN_CARDINALITY", "0");
                            field(out, "PARENT_LEVEL", "0");
                            field(
                                out,
                                "PARENT_UNIQUE_NAME",
                                &format!("[{}].[{}]", dim.name, all_name),
                            );
                            field(out, "PARENT_COUNT", "0");
                            field(out, "DEPTH", "1");
                            out.push_str("</row>\n");
                        }
                    }
                }
            }
            Ok(())
        }
        None => {
            for (ordinal, m) in cube.measures.iter().enumerate() {
                row_open(out);
                field(out, "CATALOG_NAME", catalog);
                field(out, "SCHEMA_NAME", catalog);
                field(out, "CUBE_NAME", &cube.name);
                field(out, "DIMENSION_UNIQUE_NAME", "[Measures]");
                field(out, "HIERARCHY_UNIQUE_NAME", "[Measures]");
                field(out, "LEVEL_UNIQUE_NAME", "[Measures].[MeasuresLevel]");
                field(out, "LEVEL_NUMBER", "0");
                field(out, "MEMBER_ORDINAL", &ordinal.to_string());
                field(out, "MEMBER_NAME", &m.name);
                field(
                    out,
                    "MEMBER_UNIQUE_NAME",
                    &format!("[Measures].[{}]", m.name),
                );
                field(out, "MEMBER_TYPE", "1");
                field(out, "MEMBER_CAPTION", &m.name);
                field(out, "CHILDREN_CARDINALITY", "0");
                field(out, "PARENT_LEVEL", "0");
                field(out, "PARENT_COUNT", "0");
                field(out, "DEPTH", "0");
                out.push_str("</row>\n");
            }
            Ok(())
        }
    }
}

/// Read a string value from an Arrow array at the given row index.
fn read_string(column: &dyn Array, row: usize) -> String {
    column
        .as_any()
        .downcast_ref::<StringArray>()
        .map(|x| x.value(row).to_string())
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<LargeStringArray>()
                .map(|x| x.value(row).to_string())
        })
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<Int16Array>()
                .map(|x| x.value(row).to_string())
        })
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<Int32Array>()
                .map(|x| x.value(row).to_string())
        })
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<Int64Array>()
                .map(|x| x.value(row).to_string())
        })
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<UInt16Array>()
                .map(|x| x.value(row).to_string())
        })
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<UInt32Array>()
                .map(|x| x.value(row).to_string())
        })
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<UInt64Array>()
                .map(|x| x.value(row).to_string())
        })
        // ClickHouse's native Arrow output types String columns as Binary (or
        // BinaryView). The native client path is the only one that reaches it,
        // and dropping those values here is what left dimension fields empty in
        // Excel even though the connector answered real rows.
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<arrow::array::BinaryArray>()
                .and_then(|a| {
                    (!a.is_null(row))
                        .then(|| a.value(row))
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .map(str::to_string)
                })
        })
        .or_else(|| {
            column
                .as_any()
                .downcast_ref::<arrow::array::BinaryViewArray>()
                .and_then(|a| {
                    (!a.is_null(row))
                        .then(|| a.value(row))
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .map(str::to_string)
                })
        })
        .unwrap_or_default()
}

// ── Rowset XSDs (field order mirrors eMondrian's; Excel validates) ──

const CUBES_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
<xsd:element name="root">
<xsd:complexType>
<xsd:sequence>
<xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
</xsd:sequence>
</xsd:complexType>
</xsd:element>
<xsd:simpleType name="uuid">
<xsd:restriction base="xsd:string">
<xsd:pattern value="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"/>
</xsd:restriction>
</xsd:simpleType>
<xsd:complexType name="row">
<xsd:sequence>
<xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string"/>
<xsd:element sql:field="CUBE_TYPE" name="CUBE_TYPE" type="xsd:string"/>
<xsd:element sql:field="CUBE_GUID" name="CUBE_GUID" type="uuid" minOccurs="0"/>
<xsd:element sql:field="CREATED_ON" name="CREATED_ON" type="xsd:dateTime" minOccurs="0"/>
<xsd:element sql:field="LAST_SCHEMA_UPDATE" name="LAST_SCHEMA_UPDATE" type="xsd:dateTime" minOccurs="0"/>
<xsd:element sql:field="SCHEMA_UPDATED_BY" name="SCHEMA_UPDATED_BY" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="LAST_DATA_UPDATE" name="LAST_DATA_UPDATE" type="xsd:dateTime" minOccurs="0"/>
<xsd:element sql:field="DATA_UPDATED_BY" name="DATA_UPDATED_BY" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="IS_DRILLTHROUGH_ENABLED" name="IS_DRILLTHROUGH_ENABLED" type="xsd:boolean"/>
<xsd:element sql:field="IS_LINKABLE" name="IS_LINKABLE" type="xsd:boolean"/>
<xsd:element sql:field="IS_WRITE_ENABLED" name="IS_WRITE_ENABLED" type="xsd:boolean"/>
<xsd:element sql:field="IS_SQL_ENABLED" name="IS_SQL_ENABLED" type="xsd:boolean"/>
<xsd:element sql:field="CUBE_CAPTION" name="CUBE_CAPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="BASE_CUBE_NAME" name="BASE_CUBE_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="DIMENSIONS" name="DIMENSIONS" minOccurs="0"/>
<xsd:element sql:field="SETS" name="SETS" minOccurs="0"/>
<xsd:element sql:field="MEASURES" name="MEASURES" minOccurs="0"/>
<xsd:element sql:field="CUBE_SOURCE" name="CUBE_SOURCE" type="xsd:int" minOccurs="0"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

const MEASURES_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
<xsd:element name="root">
<xsd:complexType>
<xsd:sequence>
<xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
</xsd:sequence>
</xsd:complexType>
</xsd:element>
<xsd:simpleType name="uuid">
<xsd:restriction base="xsd:string">
<xsd:pattern value="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"/>
</xsd:restriction>
</xsd:simpleType>
<xsd:complexType name="row">
<xsd:sequence>
<xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string"/>
<xsd:element sql:field="MEASURE_NAME" name="MEASURE_NAME" type="xsd:string"/>
<xsd:element sql:field="MEASURE_UNIQUE_NAME" name="MEASURE_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="MEASURE_CAPTION" name="MEASURE_CAPTION" type="xsd:string"/>
<xsd:element sql:field="MEASURE_GUID" name="MEASURE_GUID" type="uuid" minOccurs="0"/>
<xsd:element sql:field="MEASURE_AGGREGATOR" name="MEASURE_AGGREGATOR" type="xsd:int"/>
<xsd:element sql:field="DATA_TYPE" name="DATA_TYPE" type="xsd:unsignedShort"/>
<xsd:element sql:field="MEASURE_IS_VISIBLE" name="MEASURE_IS_VISIBLE" type="xsd:boolean"/>
<xsd:element sql:field="LEVELS_LIST" name="LEVELS_LIST" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="MEASUREGROUP_NAME" name="MEASUREGROUP_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="MEASURE_DISPLAY_FOLDER" name="MEASURE_DISPLAY_FOLDER" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="DEFAULT_FORMAT_STRING" name="DEFAULT_FORMAT_STRING" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_SOURCE" name="CUBE_SOURCE" type="xsd:unsignedShort" minOccurs="0"/>
<xsd:element sql:field="MEASURE_VISIBILITY" name="MEASURE_VISIBILITY" type="xsd:unsignedShort" minOccurs="0"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

const DIMENSIONS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
<xsd:element name="root">
<xsd:complexType>
<xsd:sequence>
<xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
</xsd:sequence>
</xsd:complexType>
</xsd:element>
<xsd:simpleType name="uuid">
<xsd:restriction base="xsd:string">
<xsd:pattern value="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"/>
</xsd:restriction>
</xsd:simpleType>
<xsd:complexType name="row">
<xsd:sequence>
<xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_NAME" name="DIMENSION_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_GUID" name="DIMENSION_GUID" type="uuid" minOccurs="0"/>
<xsd:element sql:field="DIMENSION_CAPTION" name="DIMENSION_CAPTION" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_ORDINAL" name="DIMENSION_ORDINAL" type="xsd:unsignedInt"/>
<xsd:element sql:field="DIMENSION_TYPE" name="DIMENSION_TYPE" type="xsd:short"/>
<xsd:element sql:field="DIMENSION_CARDINALITY" name="DIMENSION_CARDINALITY" type="xsd:unsignedInt"/>
<xsd:element sql:field="DEFAULT_HIERARCHY" name="DEFAULT_HIERARCHY" type="xsd:string"/>
<xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="IS_VIRTUAL" name="IS_VIRTUAL" type="xsd:boolean" minOccurs="0"/>
<xsd:element sql:field="IS_READWRITE" name="IS_READWRITE" type="xsd:boolean" minOccurs="0"/>
<xsd:element sql:field="DIMENSION_UNIQUE_SETTINGS" name="DIMENSION_UNIQUE_SETTINGS" type="xsd:int" minOccurs="0"/>
<xsd:element sql:field="DIMENSION_MASTER_UNIQUE_NAME" name="DIMENSION_MASTER_UNIQUE_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="DIMENSION_IS_VISIBLE" name="DIMENSION_IS_VISIBLE" type="xsd:boolean" minOccurs="0"/>
<xsd:element sql:field="HIERARCHIES" name="HIERARCHIES" minOccurs="0"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

// Column list copied from the eMondrian oracle
// (`docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md` § MDSCHEMA_HIERARCHIES). MSOLAP
// builds `CubeDef.Dimension.Hierarchies` from these rows and resolves each
// dimension's `MDSCHEMA_DIMENSIONS.DEFAULT_HIERARCHY` against
// `HIERARCHY_UNIQUE_NAME`; `DEFAULT_MEMBER`/`ALL_MEMBER` are what ADOMD uses to
// position the dimension's default member. The previous shape invented
// `DEFAULT_HIERARCHY` (a boolean that belongs to no XMLA rowset) and omitted
// `DEFAULT_MEMBER`/`ALL_MEMBER`, so a dimension had no usable hierarchy.
const HIERARCHIES_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
<xsd:element name="root">
<xsd:complexType>
<xsd:sequence>
<xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
</xsd:sequence>
</xsd:complexType>
</xsd:element>
<xsd:simpleType name="uuid">
<xsd:restriction base="xsd:string">
<xsd:pattern value="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"/>
</xsd:restriction>
</xsd:simpleType>
<xsd:complexType name="row">
<xsd:sequence>
<xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_NAME" name="HIERARCHY_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_UNIQUE_NAME" name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_GUID" name="HIERARCHY_GUID" type="uuid" minOccurs="0"/>
<xsd:element sql:field="HIERARCHY_CAPTION" name="HIERARCHY_CAPTION" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_TYPE" name="DIMENSION_TYPE" type="xsd:short"/>
<xsd:element sql:field="HIERARCHY_CARDINALITY" name="HIERARCHY_CARDINALITY" type="xsd:unsignedInt"/>
<xsd:element sql:field="DEFAULT_MEMBER" name="DEFAULT_MEMBER" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="ALL_MEMBER" name="ALL_MEMBER" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="STRUCTURE" name="STRUCTURE" type="xsd:short"/>
<xsd:element sql:field="IS_VIRTUAL" name="IS_VIRTUAL" type="xsd:boolean"/>
<xsd:element sql:field="IS_READWRITE" name="IS_READWRITE" type="xsd:boolean"/>
<xsd:element sql:field="DIMENSION_UNIQUE_SETTINGS" name="DIMENSION_UNIQUE_SETTINGS" type="xsd:int"/>
<xsd:element sql:field="DIMENSION_IS_VISIBLE" name="DIMENSION_IS_VISIBLE" type="xsd:boolean"/>
<xsd:element sql:field="HIERARCHY_ORDINAL" name="HIERARCHY_ORDINAL" type="xsd:unsignedInt"/>
<xsd:element sql:field="DIMENSION_IS_SHARED" name="DIMENSION_IS_SHARED" type="xsd:boolean"/>
<xsd:element sql:field="HIERARCHY_IS_VISIBLE" name="HIERARCHY_IS_VISIBLE" type="xsd:boolean"/>
<xsd:element sql:field="HIERARCHY_ORIGIN" name="HIERARCHY_ORIGIN" type="xsd:unsignedShort" minOccurs="0"/>
<xsd:element sql:field="HIERARCHY_DISPLAY_FOLDER" name="HIERARCHY_DISPLAY_FOLDER" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_SOURCE" name="CUBE_SOURCE" type="xsd:unsignedShort" minOccurs="0"/>
<xsd:element sql:field="HIERARCHY_VISIBILITY" name="HIERARCHY_VISIBILITY" type="xsd:unsignedShort" minOccurs="0"/>
<xsd:element sql:field="PARENT_CHILD" name="PARENT_CHILD" type="xsd:boolean" minOccurs="0"/>
<xsd:element sql:field="LEVELS" name="LEVELS" minOccurs="0"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

// Column list copied from the eMondrian oracle
// (`docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md` § MDSCHEMA_LEVELS). MSOLAP joins
// `MDSCHEMA_MEMBERS.LEVEL_UNIQUE_NAME` to `LEVEL_UNIQUE_NAME` here, so both must
// be emitted from the same helper — a divergence renders the dimension empty.
const LEVELS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
<xsd:element name="root">
<xsd:complexType>
<xsd:sequence>
<xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
</xsd:sequence>
</xsd:complexType>
</xsd:element>
<xsd:simpleType name="uuid">
<xsd:restriction base="xsd:string">
<xsd:pattern value="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"/>
</xsd:restriction>
</xsd:simpleType>
<xsd:complexType name="row">
<xsd:sequence>
<xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_UNIQUE_NAME" name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_NAME" name="LEVEL_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_UNIQUE_NAME" name="LEVEL_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_GUID" name="LEVEL_GUID" type="uuid" minOccurs="0"/>
<xsd:element sql:field="LEVEL_CAPTION" name="LEVEL_CAPTION" type="xsd:string"/>
<xsd:element sql:field="LEVEL_NUMBER" name="LEVEL_NUMBER" type="xsd:unsignedInt"/>
<xsd:element sql:field="LEVEL_CARDINALITY" name="LEVEL_CARDINALITY" type="xsd:unsignedInt"/>
<xsd:element sql:field="LEVEL_TYPE" name="LEVEL_TYPE" type="xsd:int"/>
<xsd:element sql:field="CUSTOM_ROLLUP_SETTINGS" name="CUSTOM_ROLLUP_SETTINGS" type="xsd:int"/>
<xsd:element sql:field="LEVEL_UNIQUE_SETTINGS" name="LEVEL_UNIQUE_SETTINGS" type="xsd:int"/>
<xsd:element sql:field="LEVEL_IS_VISIBLE" name="LEVEL_IS_VISIBLE" type="xsd:boolean"/>
<xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="LEVEL_ORIGIN" name="LEVEL_ORIGIN" type="xsd:unsignedShort" minOccurs="0"/>
<xsd:element sql:field="CUBE_SOURCE" name="CUBE_SOURCE" type="xsd:unsignedShort" minOccurs="0"/>
<xsd:element sql:field="LEVEL_VISIBILITY" name="LEVEL_VISIBILITY" type="xsd:unsignedShort" minOccurs="0"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

const MEMBERS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
<xsd:element name="root">
<xsd:complexType>
<xsd:sequence>
<xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
</xsd:sequence>
</xsd:complexType>
</xsd:element>
<xsd:simpleType name="uuid">
<xsd:restriction base="xsd:string">
<xsd:pattern value="[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"/>
</xsd:restriction>
</xsd:simpleType>
<xsd:complexType name="row">
<xsd:sequence>
<xsd:element sql:field="CATALOG_NAME" name="CATALOG_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="SCHEMA_NAME" name="SCHEMA_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUBE_NAME" name="CUBE_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_UNIQUE_NAME" name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_UNIQUE_NAME" name="LEVEL_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_NUMBER" name="LEVEL_NUMBER" type="xsd:unsignedInt"/>
<xsd:element sql:field="MEMBER_ORDINAL" name="MEMBER_ORDINAL" type="xsd:unsignedInt"/>
<xsd:element sql:field="MEMBER_NAME" name="MEMBER_NAME" type="xsd:string"/>
<xsd:element sql:field="MEMBER_UNIQUE_NAME" name="MEMBER_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="MEMBER_TYPE" name="MEMBER_TYPE" type="xsd:int"/>
<xsd:element sql:field="MEMBER_GUID" name="MEMBER_GUID" type="uuid" minOccurs="0"/>
<xsd:element sql:field="MEMBER_CAPTION" name="MEMBER_CAPTION" type="xsd:string"/>
<xsd:element sql:field="CHILDREN_CARDINALITY" name="CHILDREN_CARDINALITY" type="xsd:unsignedInt"/>
<xsd:element sql:field="PARENT_LEVEL" name="PARENT_LEVEL" type="xsd:unsignedInt"/>
<xsd:element sql:field="PARENT_UNIQUE_NAME" name="PARENT_UNIQUE_NAME" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="PARENT_COUNT" name="PARENT_COUNT" type="xsd:unsignedInt"/>
<xsd:element sql:field="TREE_OP" name="TREE_OP" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="DEPTH" name="DEPTH" type="xsd:int" minOccurs="0"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::record_batch::RecordBatch;
    use async_trait::async_trait;
    use rolap_connector::Capabilities;

    fn model() -> SemanticModel {
        let text = include_str!("../../../crates/rolap-ir/tests/fixtures/foodmart.yaml");
        SemanticModel::load_str(text, "foodmart.yaml").unwrap()
    }

    /// Mock connector for tests: returns empty batches for any query.
    /// The `members()` function only calls it when a DIMENSION_NAME
    /// restriction is present; measure-member tests never reach it.
    struct MockConnector;

    #[async_trait]
    impl DatabaseConnector for MockConnector {
        async fn execute(&self, _sql: &str) -> Result<Vec<RecordBatch>, Error> {
            Ok(vec![])
        }
        async fn execute_with_id(
            &self,
            _sql: &str,
            _query_id: &str,
        ) -> Result<Vec<RecordBatch>, Error> {
            Ok(vec![])
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn name(&self) -> &'static str {
            "mock"
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), Error> {
            Ok(())
        }
    }

    /// Mock connector that answers a dimension query with the `Binary` columns
    /// ClickHouse's native Arrow output actually produces for a String column,
    /// so the `read_string` Binary branch (and the `members()` reader that
    /// depends on it) is exercised against the real type, not a guess.
    struct BinaryMembersConnector;

    #[async_trait]
    impl DatabaseConnector for BinaryMembersConnector {
        async fn execute(&self, _sql: &str) -> Result<Vec<RecordBatch>, Error> {
            let array = arrow::array::BinaryArray::from(vec![
                Some(b"Drink".as_slice()),
                Some(b"Food".as_slice()),
                Some(b"Non-Consumable".as_slice()),
            ]);
            let batch = RecordBatch::try_from_iter(vec![(
                "untitled",
                std::sync::Arc::new(array) as arrow::array::ArrayRef,
            )])
            .expect("binary batch");
            Ok(vec![batch])
        }
        async fn execute_with_id(
            &self,
            _sql: &str,
            _query_id: &str,
        ) -> Result<Vec<RecordBatch>, Error> {
            Ok(vec![])
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn name(&self) -> &'static str {
            "binary-members"
        }
        async fn cancel(&self, _query_id: &str) -> Result<(), Error> {
            Ok(())
        }
    }

    /// Helper that routes through the mock connector so existing test calls
    /// don't need to change their shape.
    async fn rowset_mc(
        model: &SemanticModel,
        request_type: &str,
        restrictions: &[(&str, &str)],
    ) -> Result<String, DiscoverError> {
        rowset(model, &MockConnector, request_type, restrictions).await
    }

    #[tokio::test]
    async fn cubes_rowset_has_sales() {
        let xml = rowset_mc(&model(), "MDSCHEMA_CUBES", &[]).await.unwrap();
        assert!(xml.contains("<CUBE_NAME>Sales</CUBE_NAME>"), "{xml}");
        assert!(xml.contains("<CUBE_TYPE>CUBE</CUBE_TYPE>"), "{xml}");
        assert!(xml.contains("<CUBE_SOURCE>1</CUBE_SOURCE>"), "{xml}");
    }

    /// Excel's Data Connection Wizard populates its database dropdown from
    /// `MDSCHEMA_CATALOGS`, and reports "cannot obtain a list of databases
    /// from the specified data source" when the server answers anything else.
    /// Captured 2026-10-08 from the real Excel wizard: the session handshake
    /// completed, then MDSCHEMA_CATALOGS was answered with "unknown Discover
    /// request type 'MDSCHEMA_CATALOGS'" - a 400 transport fault MSOLAP never
    /// falls back from.
    /// `DBSCHEMA_CATALOGS` is the rowset the spec (and `DISCOVER_SCHEMA_ROWSETS`)
    /// names for "list my databases", and it is what a wizard-driven client reads
    /// to fill its database dropdown. The oracle answers it with the catalog row;
    /// answering it empty left the dropdown blank in a live Excel session even
    /// though `MDSCHEMA_CATALOGS` was correct -- two rowset names, one list.
    ///
    /// Shape follows the oracle's captured answer (`docs/
    /// EMONDRIAN-XMLA-ROWSET-REFERENCE.md`): `CATALOG_NAME`, `DESCRIPTION`,
    /// `ROLES`, then an optional `DATE_MODIFIED` we omit, because a "last
    /// modified" is deployment state this server does not track and a fake
    /// timestamp would be a lie a client could act on.
    #[tokio::test]
    async fn dbschema_catalogs_rowset_lists_the_catalog() {
        let xml = rowset_mc(&model(), "DBSCHEMA_CATALOGS", &[]).await.unwrap();
        assert!(xml.starts_with("<root"), "{xml}");
        assert!(xml.ends_with("</root>"), "{xml}");
        assert_eq!(xml.matches("<row>").count(), 1, "{xml}");
        assert!(
            xml.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"),
            "{xml}"
        );
        // Every column the oracle declares must be present with a matching
        // sql:field, or MSOLAP parses the rowset as malformed.
        for column in ["CATALOG_NAME", "DESCRIPTION", "ROLES", "DATE_MODIFIED"] {
            assert!(
                xml.contains(&format!(
                    r#"<xsd:element sql:field="{column}" name="{column}""#
                )),
                "column {column} is missing from the schema: {xml}"
            );
        }
        // The optional timestamp is omitted, not emitted empty.
        assert!(!xml.contains("<DATE_MODIFIED>"), "{xml}");
        // The same restriction that broke the MDSCHEMA_ path must not empty
        // this one either: MSOLAP sends `<CATALOG_NAME><Value>FoodMart</Value>`.
        let wrapped = rowset_mc(
            &model(),
            "DBSCHEMA_CATALOGS",
            &[("CATALOG_NAME", "FoodMart")],
        )
        .await
        .unwrap();
        assert_eq!(wrapped.matches("<row>").count(), 1, "{wrapped}");
        // A restriction naming some other catalog matches nothing.
        let other = rowset_mc(&model(), "DBSCHEMA_CATALOGS", &[("CATALOG_NAME", "Nope")])
            .await
            .unwrap();
        assert!(!other.contains("<row>"), "{other}");
    }

    /// `MDSCHEMA_CATALOGS` is what the Excel/Power Query wizard lists before it
    /// knows a cube. It had no `#[tokio::test]` attribute, so it never ran and
    /// clippy reported it as dead code - a test that asserts nothing is worse
    /// than no test, because the shape looks covered.
    #[tokio::test]
    async fn mdschema_catalogs_rowset_lists_the_catalog() {
        let xml = rowset_mc(&model(), "MDSCHEMA_CATALOGS", &[]).await.unwrap();
        assert!(xml.starts_with("<root"), "{xml}");
        assert!(xml.ends_with("</root>"), "{xml}");
        assert!(
            xml.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"),
            "{xml}"
        );
        // The schema field names must match the row element names exactly,
        // or MSOLAP parses the rowset as malformed.
        assert!(
            xml.contains(r#"sql:field="CATALOG_NAME" name="CATALOG_NAME""#),
            "{xml}"
        );
    }

    /// Excel restricts the cube list by `CATALOG_NAME` once the user picks a
    /// database in the connection wizard (database list -> cube list), and
    /// the restriction gate rejected it outright with "restriction
    /// 'CATALOG_NAME' is not supported". This is the spec's primary
    /// restriction on `MDSCHEMA_CUBES`, next to `CUBE_NAME`.
    #[tokio::test]
    async fn mdschema_cubes_accepts_catalog_name_restriction() {
        let xml = rowset_mc(&model(), "MDSCHEMA_CUBES", &[("CATALOG_NAME", "FoodMart")])
            .await
            .unwrap();
        assert!(xml.contains("<CUBE_NAME>"), "{xml}");
    }

    /// A `CATALOG_NAME` naming a catalog this server does not serve matches
    /// nothing: an empty rowset with the schema intact, the way the XMLA
    /// spec prescribes, so Excel shows an empty list instead of an error.
    #[tokio::test]
    async fn mdschema_cubes_unknown_catalog_restriction_yields_no_rows() {
        let xml = rowset_mc(&model(), "MDSCHEMA_CUBES", &[("CATALOG_NAME", "Sales")])
            .await
            .unwrap();
        assert!(xml.contains(r#"schema"#), "{xml}");
        assert!(!xml.contains("<row>"), "{xml}");
    }

    /// `MDSCHEMA_CATALOGS` is not cube-scoped, so it must be answered before
    /// the CUBE_NAME restriction gate rejects an unrelated restriction.
    #[tokio::test]
    async fn mdschema_catalogs_ignores_unrelated_restrictions() {
        let xml = rowset_mc(
            &model(),
            "MDSCHEMA_CATALOGS",
            &[("CATALOG_NAME", "FoodMart")],
        )
        .await
        .unwrap();
        assert!(
            xml.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"),
            "{xml}"
        );
    }

    /// A restriction naming a catalog this server does not have answers with
    /// an empty rowset, the way the MDSCHEMA_* rowsets treat an unknown cube.
    #[tokio::test]
    async fn mdschema_catalogs_filters_unknown_catalog_name() {
        let xml = rowset_mc(&model(), "MDSCHEMA_CATALOGS", &[("CATALOG_NAME", "Sales")])
            .await
            .unwrap();
        assert!(!xml.contains("<row>"), "{xml}");
    }

    /// `DISCOVER_SCHEMA_ROWSETS` is the spec's way for a client to learn
    /// which rowsets a provider supports, and MSOLAP asks it before *any*
    /// `MDSCHEMA_*` call. The previous answer used invented column names
    /// (`RestrictionsName`, a `Restrictions` column typed `xsd:any`), which
    /// MSOLAP could not parse: it then never asked for a single `MDSCHEMA_*`
    /// rowset, so the pivot field list stayed empty and
    /// `PivotCache.CreatePivotTable` failed with 1004 in real Excel.
    ///
    /// The shape here is the eMondrian oracle's, captured with
    /// `test-workspace/scripts/discover-probe.ps1 -RequestType
    /// DISCOVER_SCHEMA_ROWSETS`: `SchemaName`, `SchemaGuid`, a *repeating*
    /// `Restrictions` element carrying `Name`/`Type`, `Description`, and an
    /// optional `RestrictionsMask`.
    #[tokio::test]
    async fn discover_schema_rowsets_lists_the_supported_rowsets() {
        let xml = rowset_mc(&model(), "DISCOVER_SCHEMA_ROWSETS", &[])
            .await
            .unwrap();
        assert!(
            xml.contains("<SchemaName>DISCOVER_DATASOURCES</SchemaName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<SchemaName>MDSCHEMA_CUBES</SchemaName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<SchemaName>MDSCHEMA_MEASURES</SchemaName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<SchemaName>MDSCHEMA_MEMBERS</SchemaName>"),
            "{xml}"
        );
        // MSOLAP asks each of these by name on the pivot path (captured through
        // the logging proxy: eMondrian receives MDSCHEMA_PROPERTIES,
        // DISCOVER_LITERALS, MDSCHEMA_SETS and MDSCHEMA_MEASUREGROUPS after
        // this rowset). Leaving them out of the advertised list made MSOLAP
        // stop before asking for any cube metadata at all.
        assert!(
            xml.contains("<SchemaName>MDSCHEMA_PROPERTIES</SchemaName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<SchemaName>MDSCHEMA_SETS</SchemaName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<SchemaName>MDSCHEMA_MEASUREGROUPS</SchemaName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<SchemaName>DISCOVER_LITERALS</SchemaName>"),
            "{xml}"
        );

        // The restriction list is what tells MSOLAP that CATALOG_NAME and
        // CUBE_NAME are safe to send. It is a nested Name/Type pair, repeated
        // once per restriction -- not a comma-separated string.
        assert!(
            xml.contains(
                "<Restrictions><Name>CUBE_NAME</Name><Type>xsd:string</Type></Restrictions>"
            ),
            "{xml}"
        );
        // A stable GUID per rowset; MSOLAP matches rowsets by name but the
        // column must exist and be well formed.
        assert!(
            xml.contains("<SchemaGuid>C8B522DC-5CF3-11CE-ADE5-00AA0044773D</SchemaGuid>"),
            "MEASURES keeps its registered OLE DB schema GUID: {xml}"
        );
        assert!(xml.contains("<Description>"), "{xml}");

        // The invented column names are gone, and the schema declares the
        // nested restriction shape rather than `xsd:any`.
        assert!(!xml.contains("RestrictionsName"), "{xml}");
        assert!(!xml.contains("xsd:any"), "{xml}");
        assert!(
            xml.contains(r#"<xsd:element sql:field="Restrictions" name="Restrictions" minOccurs="0" maxOccurs="unbounded">"#),
            "{xml}"
        );
        assert!(
            xml.contains(r#"<xsd:element sql:field="SchemaGuid" name="SchemaGuid" type="uuid" minOccurs="0"/>"#),
            "{xml}"
        );
        assert!(
            xml.contains(r#"<xsd:element name="Name" type="xsd:string" sql:field="Name"/>"#),
            "{xml}"
        );
    }

    /// The advertised list and the answerable set are the same 27 rowsets, in
    /// both directions.
    ///
    /// This is the invariant whose absence broke the Excel pivot path: our list
    /// had 13 of the 27 rows the eMondrian oracle advertises, MSOLAP answered
    /// that by ending the session immediately after `DISCOVER_SCHEMA_ROWSETS`,
    /// and the pivot cache was created with no fields at all — which Excel
    /// reported as `0x800A03EC` from `CreatePivotTable`, naming nothing.
    ///
    /// The list alone is not enough, so the second half asserts the reverse:
    /// every name that is advertised must also be answerable. A rowset we
    /// advertise and then fault on is strictly worse than one we hide, because
    /// MSOLAP asks for it by name and treats the fault as "this provider is
    /// unusable".
    #[tokio::test]
    async fn advertised_rowsets_are_exactly_answerable_rowsets() {
        // The 27 rowsets our pivot cache must survive, in the oracle's order.
        const WALKED: &[&str] = SERVED_ROWSETS;

        let list = rowset_mc(&model(), "DISCOVER_SCHEMA_ROWSETS", &[])
            .await
            .unwrap();
        for name in WALKED {
            assert!(
                list.contains(&format!("<SchemaName>{name}</SchemaName>")),
                "{name} is not advertised: {list}"
            );
        }
        // Nothing extra, or the list stops being a contract: a client that
        // trusts it would ask for a rowset we cannot answer.
        let advertised: Vec<&str> = list
            .split("<SchemaName>")
            .skip(1)
            .take_while(|part| part.contains("</SchemaName>"))
            .map(|part| &part[..part.find("</SchemaName>").unwrap()])
            .collect();
        assert_eq!(
            WALKED.len(),
            advertised.len(),
            "advertised more than the answerable set: {advertised:#?}"
        );

        for name in WALKED {
            let xml = rowset_mc(&model(), name, &[("CUBE_NAME", "Sales")])
                .await
                .unwrap_or_else(|error| panic!("{name} is advertised but faulted: {error}"));
            assert!(
                xml.contains("<root"),
                "{name} answered with something unparseable: {xml}"
            );
        }
    }

    /// The `DBSCHEMA_*` / `MDSCHEMA_ACTIONS` / `MDSCHEMA_KPIS` /
    /// `MDSCHEMA_FUNCTIONS` rowsets exist to be asked for: this server has no
    /// database-side objects, actions, KPIs or MDX function library to report,
    /// so each is honestly empty — but it must still parse as a rowset with a
    /// schema, because MSOLAP asks for it by name after reading the list and a
    /// fault ends the connection.
    #[tokio::test]
    async fn empty_rowsets_are_present_and_parse() {
        for name in [
            "DBSCHEMA_COLUMNS",
            "DBSCHEMA_PROVIDER_TYPES",
            "DBSCHEMA_SCHEMATA",
            "DBSCHEMA_SOURCE_TABLES",
            "DBSCHEMA_TABLES",
            "DBSCHEMA_TABLES_INFO",
            "DISCOVER_ENUMERATORS",
            "DISCOVER_KEYWORDS",
            "DISCOVER_XML_METADATA",
            "MDSCHEMA_ACTIONS",
            "MDSCHEMA_FUNCTIONS",
            "MDSCHEMA_KPIS",
        ] {
            // Sent with no restriction: a client may ask for one of these with
            // the restrictions it read off the advertised list (TABLE_NAME,
            // Keyword, COORDINATE, ...), and every one of those must be
            // accepted rather than refused as an unsupported restriction,
            // because the rowset is empty regardless of what narrows it.
            for restrictions in [
                &[][..],
                &[("CUBE_NAME", "Sales")][..],
                &[("TABLE_NAME", "sales_fact")][..],
                &[("DATA_TYPE", "130")][..],
                &[("EnumName", "something")][..],
                &[("Keyword", "select")][..],
                &[("ACTION_NAME", "Drillthrough")][..],
                &[("COORDINATE", "[Measures].[Unit Sales]")][..],
                &[("KPI_NAME", "Growth")][..],
                &[("FUNCTION_NAME", "TopCount")][..],
            ] {
                let xml = rowset_mc(&model(), name, restrictions)
                    .await
                    .unwrap_or_else(|error| panic!("{name} {restrictions:?} faulted: {error}"));
                assert!(
                    !xml.contains("<row>"),
                    "{name} {restrictions:?} unexpectedly has rows: {xml}"
                );
                assert!(
                    xml.contains("xsd:element sql:field=\""),
                    "{name} answered without a schema: {xml}"
                );
            }
        }
    }

    /// `MDSCHEMA_MEASUREGROUP_DIMENSIONS` is the one new rowset with real
    /// content: each dimension this cube's measure group relates to. Excel
    /// walks it to learn which hierarchies back the measure group, and the
    /// cardinality words are the ones the OLE DB spec defines (`ONE`/`MANY`
    /// for the measure group's relationship cardinality).
    #[tokio::test]
    async fn measuregroup_dimensions_lists_every_dimension() {
        let xml = rowset_mc(
            &model(),
            "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
            &[("CUBE_NAME", "Sales")],
        )
        .await
        .unwrap();
        // The measures dimension plus the cube's three real ones (fixture has Time, Product, Store).
        assert_eq!(xml.matches("<row>").count(), 4, "{xml}");
        for dimension in ["Measures", "Time", "Product", "Store"] {
            assert!(
                xml.contains(&format!(
                    "<DIMENSION_UNIQUE_NAME>[{dimension}]</DIMENSION_UNIQUE_NAME>"
                )),
                "missing dimension {dimension}: {xml}"
            );
        }
        assert!(
            xml.contains("<MEASUREGROUP_CARDINALITY>ONE</MEASUREGROUP_CARDINALITY>"),
            "{xml}"
        );
        assert!(
            xml.contains("<DIMENSION_CARDINALITY>MANY</DIMENSION_CARDINALITY>"),
            "{xml}"
        );
        // A typed boolean, not an empty element: this is the same class of
        // defect that once stopped the metadata read at MDSCHEMA_DIMENSIONS.
        assert!(!xml.contains("<DIMENSION_IS_VISIBLE/>"), "{xml}");
    }

    /// `MDSCHEMA_PROPERTIES` carries the intrinsic member/cell property
    /// vocabulary (`VALUE`, `FORMATTED_VALUE`, `BACK_COLOR`, …), which MSOLAP
    /// asks for immediately after `DISCOVER_SCHEMA_ROWSETS`. They are OLE DB
    /// standard properties, not cube facts, so the same set applies to every
    /// deployment. The oracle answers this rowset only when `PROPERTY_TYPE=2`
    /// (cell properties) is present — without it, or with type 1, the rowset is
    /// empty — so the test restricts by it.
    #[tokio::test]
    async fn mdschema_properties_reports_the_intrinsic_properties() {
        let xml = rowset_mc(
            &model(),
            "MDSCHEMA_PROPERTIES",
            &[("CUBE_NAME", "Sales"), ("PROPERTY_TYPE", "2")],
        )
        .await
        .unwrap();
        for name in [
            "VALUE",
            "FORMATTED_VALUE",
            "FORMAT_STRING",
            "BACK_COLOR",
            "FORE_COLOR",
            "FONT_NAME",
            "SOLVE_ORDER",
        ] {
            assert!(
                xml.contains(&format!("<PROPERTY_NAME>{name}</PROPERTY_NAME>")),
                "{name} is missing: {xml}"
            );
        }
        // PROPERTY_TYPE 2 = member property; DATA_TYPE 130 = string,
        // 12 = variant, 19 = unsigned int, 3 = int.
        assert!(xml.contains("<PROPERTY_TYPE>2</PROPERTY_TYPE>"), "{xml}");
        assert!(
            xml.contains(
                r#"<xsd:element sql:field="PROPERTY_NAME" name="PROPERTY_NAME" type="xsd:string"/>"#
            ),
            "{xml}"
        );
        // No member properties beyond the intrinsic set, so no row may claim a
        // cube-scoped one.
        assert!(!xml.contains("<MEMBER_UNIQUE_NAME>"), "{xml}");
    }

    /// `DISCOVER_LITERALS` tells a client how to quote identifiers. MSOLAP
    /// asks for it before it builds the pivot field list; a fault here is one
    /// more reason to abandon the connection.
    #[tokio::test]
    async fn discover_literals_reports_mdx_quoting() {
        let xml = rowset_mc(&model(), "DISCOVER_LITERALS", &[]).await.unwrap();
        assert!(
            xml.contains("<LiteralName>DBLITERAL_QUOTE</LiteralName>"),
            "{xml}"
        );
        assert!(xml.contains("<LiteralValue>[</LiteralValue>"), "{xml}");
        assert!(
            xml.contains("<LiteralName>DBLITERAL_QUOTE_SUFFIX</LiteralName>"),
            "{xml}"
        );
        assert!(xml.contains("<LiteralValue>]</LiteralValue>"), "{xml}");
        assert!(
            xml.contains("<LiteralNameEnumValue>15</LiteralNameEnumValue>"),
            "{xml}"
        );
        // An identifier may not start with a digit: `[1997]` is a member, not a
        // name, and the quoting rule is what tells MSOLAP to bracket it.
        assert!(
            xml.contains("<LiteralInvalidStartingChars>0123456789</LiteralInvalidStartingChars>"),
            "{xml}"
        );
    }

    /// The semantic model has no named sets, so this rowset is honestly empty —
    /// but it must still exist, with a parseable schema, because MSOLAP asks
    /// for it and treats a fault as "provider is not usable".
    #[tokio::test]
    async fn mdschema_sets_is_empty_but_well_formed() {
        let xml = rowset_mc(&model(), "MDSCHEMA_SETS", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        assert!(xml.contains("<root"), "{xml}");
        assert!(!xml.contains("<row>"), "{xml}");
        assert!(xml.contains(r#"name="SET_NAME""#), "{xml}");
        assert!(xml.contains(r#"name="EXPRESSION""#), "{xml}");
    }

    /// One measure group per cube: every measure in this engine reads from the
    /// cube's fact table, so there is exactly one group and it is named after
    /// the cube.
    #[tokio::test]
    async fn mdschema_measuregroups_reports_the_cube() {
        let xml = rowset_mc(
            &model(),
            "MDSCHEMA_MEASUREGROUPS",
            &[("CUBE_NAME", "Sales")],
        )
        .await
        .unwrap();
        assert!(
            xml.contains("<MEASUREGROUP_NAME>Sales</MEASUREGROUP_NAME>"),
            "{xml}"
        );
        assert!(xml.contains("<CUBE_NAME>Sales</CUBE_NAME>"), "{xml}");
        assert!(
            xml.contains("<IS_WRITE_ENABLED>false</IS_WRITE_ENABLED>"),
            "{xml}"
        );
    }

    /// Excel restricts `MDSCHEMA_MEMBERS` by dimension and hierarchy (one
    /// request per cube field in the pivot field list). The restriction gate
    /// used to fault on those, so the field list never filled.
    #[tokio::test]
    async fn mdschema_members_accepts_dimension_and_hierarchy_restrictions() {
        let xml = rowset_mc(
            &model(),
            "MDSCHEMA_MEMBERS",
            &[
                ("CATALOG_NAME", "FoodMart"),
                ("CUBE_NAME", "Sales"),
                ("DIMENSION_NAME", "Product"),
                ("HIERARCHY_NAME", "Product"),
            ],
        )
        .await
        .unwrap();
        // Mock connector returns no data, so no dimension members are served,
        // but the rowset must be well-formed (no fault from the restriction).
        assert!(xml.contains("<root"), "{xml}");
        assert!(xml.contains("</root>"), "{xml}");
    }

    // MSOLAP's XSD walker resolves the named `row` type but reports
    // "Unrecognized XSD type of 'PropertyList'" for a named reference to
    // `PropertyList`, which rejects the entire response. Both nested elements
    // must therefore declare their type inline.
    #[tokio::test]
    // Every rowset is hand-built string concatenation, so an unbalanced tag is
    // easy to introduce and invisible to substring assertions - a stray
    // `</xsd:complexType>` only fails once a real parser reads it. Excel
    // reported exactly that ("XML parsing failed at line 34 ... name in the end
    // tag must match"), so actually parse each rowset here.
    async fn every_rowset_is_well_formed_xml() {
        for request_type in [
            "MDSCHEMA_CUBES",
            "MDSCHEMA_MEASURES",
            "MDSCHEMA_DIMENSIONS",
            "MDSCHEMA_HIERARCHIES",
            "MDSCHEMA_LEVELS",
            "MDSCHEMA_MEMBERS",
            "MDSCHEMA_CATALOGS",
            "DISCOVER_PROPERTIES",
            "DISCOVER_DATASOURCES",
        ] {
            let xml = rowset_mc(&model(), request_type, &[]).await.unwrap();
            let doc = format!("<wrapper>{xml}</wrapper>");
            let mut reader = quick_xml::Reader::from_str(&doc);
            reader.config_mut().check_end_names = true;
            let mut error = None;
            loop {
                match reader.read_event() {
                    Ok(quick_xml::events::Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
            }
            assert!(
                error.is_none(),
                "{request_type} is not well formed: {error:?}"
            );
        }
    }

    // `DISCOVER_PROPERTIES` is not decorative: it is how MSOLAP checks that the
    // catalog a connection string names actually exists. Excel's own sequence,
    // captured live (see docs/EXCEL-PROVIDER-0xC1030001.md), is BeginSession ->
    // `DISCOVER_PROPERTIES` restricted to `Catalog` -> EndSession, and the whole
    // connection fails with "Either the user does not have access to the
    // 'FoodMart' catalog, or the catalog does not exist" when that request
    // returns no rows. An empty rowset was the previous answer here.
    #[tokio::test]
    async fn discover_properties_reports_the_catalog() {
        let xml = rowset_mc(
            &model(),
            "DISCOVER_PROPERTIES",
            &[("PropertyName", "Catalog")],
        )
        .await
        .unwrap();
        assert!(
            xml.contains("<PropertyName>Catalog</PropertyName>"),
            "{xml}"
        );
        assert!(xml.contains("<Value>FoodMart</Value>"), "{xml}");
        // `PropertyType` is what MSOLAP uses to interpret the value; `string`
        // for the catalog, `Integer` for the msmd properties, exactly as the
        // eMondrian oracle reports them.
        assert!(xml.contains("<PropertyType>string</PropertyType>"), "{xml}");
        // The schema's field names must equal the row element names, or MSOLAP
        // parses the rowset as malformed.
        assert!(
            xml.contains(
                r#"<xsd:element sql:field="PropertyName" name="PropertyName" type="xsd:string"/>"#
            ),
            "{xml}"
        );
        assert!(
            xml.contains(
                r#"<xsd:element sql:field="IsRequired" name="IsRequired" type="xsd:boolean"/>"#
            ),
            "{xml}"
        );
    }

    #[tokio::test]
    async fn discover_properties_filters_by_property_name() {
        // A restriction naming one property must not return the others, or a
        // client matching on the first row picks the wrong property.
        let xml = rowset_mc(
            &model(),
            "DISCOVER_PROPERTIES",
            &[("PropertyName", "DbpropMsmdSubqueries")],
        )
        .await
        .unwrap();
        assert!(
            xml.contains("<PropertyName>DbpropMsmdSubqueries</PropertyName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<Value>1</Value>"),
            "subquery support must be advertised as 1 (the oracle's value): {xml}"
        );
        assert!(
            !xml.contains("<PropertyName>Catalog</PropertyName>"),
            "an unrelated property leaked past the restriction: {xml}"
        );
    }

    /// A restriction naming several properties (the shape MSOLAP actually
    /// sends, now that `<Value>` wrappers are read) reports each of them.
    ///
    /// Answering only the first is fatal in a way no unit test sees: the client
    /// asks for several properties together, and dropping the rest -- `Catalog`
    /// in particular -- makes the connection die before the schema walk starts.
    /// A name we do not implement stays unadvertised rather than being invented,
    /// so only the properties this server has can appear.
    #[tokio::test]
    async fn discover_properties_reports_every_restricted_name() {
        let xml = rowset_mc(
            &model(),
            "DISCOVER_PROPERTIES",
            &[
                ("PropertyName", "DbpropMsmdSubqueries"),
                ("PropertyName", "Catalog"),
                ("PropertyName", "Format"),
            ],
        )
        .await
        .unwrap();
        for name in ["DbpropMsmdSubqueries", "Catalog", "Format"] {
            assert!(
                xml.contains(&format!("<PropertyName>{name}</PropertyName>")),
                "{name} was asked for and is missing: {xml}"
            );
        }
        assert!(
            !xml.contains("<PropertyName>ProviderName</PropertyName>"),
            "a property nobody asked for leaked in: {xml}"
        );
    }

    /// MSOLAP sends the multi-property form
    /// `<PropertyName><Value>…</Value><Value>…</Value></PropertyName>`, which
    /// `extract_restrictions` reduces to an empty value. Treating that as "no
    /// filter" (rather than "no such property") keeps the catalog visible and
    /// lets the client pick the properties it asked for by name.
    #[tokio::test]
    async fn discover_properties_empty_restriction_reports_everything() {
        let xml = rowset_mc(&model(), "DISCOVER_PROPERTIES", &[("PropertyName", "")])
            .await
            .unwrap();
        assert!(
            xml.contains("<PropertyName>Catalog</PropertyName>"),
            "{xml}"
        );
        assert!(
            xml.contains("<PropertyName>DbpropMsmdSubqueries</PropertyName>"),
            "{xml}"
        );
    }

    #[tokio::test]
    async fn discover_properties_unknown_property_yields_no_rows() {
        let xml = rowset_mc(
            &model(),
            "DISCOVER_PROPERTIES",
            &[("PropertyName", "NoSuchProperty")],
        )
        .await
        .unwrap();
        assert!(xml.contains("<root"), "{xml}");
        assert!(
            !xml.contains("<row>"),
            "no such property must match nothing: {xml}"
        );
        // The schema survives, so the rowset is still parseable.
        assert!(xml.contains("name=\"PropertyName\""), "{xml}");
    }

    #[tokio::test]
    async fn discover_datasources_lists_the_catalog() {
        let xml = rowset_mc(&model(), "DISCOVER_DATASOURCES", &[])
            .await
            .unwrap();
        assert!(xml.contains("<DataSourceName>"), "{xml}");
    }

    #[tokio::test]
    async fn measures_rowset_lists_fixture_measures() {
        let xml = rowset_mc(&model(), "MDSCHEMA_MEASURES", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        for name in [
            "Unit Sales",
            "Store Sales",
            "Store Cost",
            "Customer Count",
            "Profit",
        ] {
            assert!(
                xml.contains(&format!("<MEASURE_NAME>{name}</MEASURE_NAME>")),
                "{xml}"
            );
        }
        assert!(
            xml.contains("<MEASURE_UNIQUE_NAME>[Measures].[Unit Sales]</MEASURE_UNIQUE_NAME>"),
            "{xml}"
        );
    }

    #[tokio::test]
    async fn dimensions_rowset_measures_first() {
        let xml = rowset_mc(&model(), "MDSCHEMA_DIMENSIONS", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        assert!(
            xml.contains("<DIMENSION_NAME>Measures</DIMENSION_NAME>"),
            "{xml}"
        );
        assert!(
            xml.contains("<DIMENSION_ORDINAL>0</DIMENSION_ORDINAL>"),
            "{xml}"
        );
        assert!(
            xml.contains("<DIMENSION_NAME>Time</DIMENSION_NAME>"),
            "{xml}"
        );
        // Every dimension row must carry a real boolean. An empty
        // `<DIMENSION_IS_VISIBLE/>` is not a valid `xsd:boolean`, and MSOLAP
        // validates the rowset against the inline schema: that one element is
        // what aborted the metadata read right after MDSCHEMA_DIMENSIONS on
        // the Excel pivot path (the client then skipped hierarchies, levels and
        // measure groups and created an empty pivot cache).
        let rows = xml.matches("<DIMENSION_NAME>").count();
        assert_eq!(
            xml.matches("<DIMENSION_IS_VISIBLE>true</DIMENSION_IS_VISIBLE>")
                .count(),
            rows,
            "{xml}"
        );
        assert!(!xml.contains("<DIMENSION_IS_VISIBLE/>"), "{xml}");
    }

    /// A field declared with a non-string type must not be emitted empty.
    /// `<DIMENSION_IS_VISIBLE/>` broke the Excel pivot path exactly this way,
    /// and the same mistake is invisible in every other test because the XML is
    /// still well-formed — only schema-validating clients notice.
    #[tokio::test]
    async fn no_typed_field_is_emitted_empty() {
        for request_type in [
            "MDSCHEMA_CUBES",
            "MDSCHEMA_MEASURES",
            "MDSCHEMA_DIMENSIONS",
            "MDSCHEMA_HIERARCHIES",
            "MDSCHEMA_LEVELS",
            "MDSCHEMA_MEMBERS",
            "MDSCHEMA_PROPERTIES",
            "MDSCHEMA_SETS",
            "MDSCHEMA_MEASUREGROUPS",
        ] {
            let xml = rowset_mc(&model(), request_type, &[("CUBE_NAME", "Sales")])
                .await
                .unwrap();
            for decl in xml.split("<xsd:element ").skip(1) {
                let Some(end) = decl.find('>') else { continue };
                let decl = &decl[..end];
                let name = decl
                    .split("sql:field=\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next());
                let kind = decl
                    .split("type=\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next());
                let (Some(name), Some(kind)) = (name, kind) else {
                    continue;
                };
                // An empty string is a valid xsd:string; every other declared
                // type rejects it.
                if kind == "xsd:string" {
                    continue;
                }
                assert!(
                    !xml.contains(&format!("<{name}/>")),
                    "{request_type}: <{name}/> is empty but declared {kind}"
                );
            }
        }
    }

    #[tokio::test]
    async fn hierarchies_and_levels_rowsets() {
        let h = rowset_mc(&model(), "MDSCHEMA_HIERARCHIES", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        assert!(
            h.contains("<HIERARCHY_NAME>Calendar</HIERARCHY_NAME>"),
            "{h}"
        );
        // A default hierarchy carries the *dimension's* unique name, as the
        // eMondrian oracle does — not `[Time].[Calendar]`.
        assert!(
            h.contains("<HIERARCHY_UNIQUE_NAME>[Time]</HIERARCHY_UNIQUE_NAME>"),
            "{h}"
        );
        assert!(
            h.contains("<DEFAULT_MEMBER>[Time].[All Times]</DEFAULT_MEMBER>"),
            "{h}"
        );
        assert!(
            h.contains("<ALL_MEMBER>[Time].[All Times]</ALL_MEMBER>"),
            "{h}"
        );
        // The Measures hierarchy is part of the oracle's answer.
        assert!(
            h.contains("<HIERARCHY_UNIQUE_NAME>[Measures]</HIERARCHY_UNIQUE_NAME>"),
            "{h}"
        );
        assert!(
            h.contains("<DEFAULT_MEMBER>[Measures].[Unit Sales]</DEFAULT_MEMBER>"),
            "{h}"
        );

        let l = rowset_mc(&model(), "MDSCHEMA_LEVELS", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        assert!(l.contains("<LEVEL_NAME>Year</LEVEL_NAME>"), "{l}");
        assert!(
            l.contains("<LEVEL_UNIQUE_NAME>[Time].[Year]</LEVEL_UNIQUE_NAME>"),
            "{l}"
        );
        assert!(
            l.contains("<LEVEL_UNIQUE_NAME>[Time].[(All)]</LEVEL_UNIQUE_NAME>"),
            "{l}"
        );
        assert!(
            l.contains("<LEVEL_UNIQUE_NAME>[Measures].[MeasuresLevel]</LEVEL_UNIQUE_NAME>"),
            "{l}"
        );
    }

    /// The failure that survived the bracketing fix: MSOLAP resolves a
    /// dimension's `MDSCHEMA_DIMENSIONS.DEFAULT_HIERARCHY` against
    /// `MDSCHEMA_HIERARCHIES.HIERARCHY_UNIQUE_NAME`, and Power Query then builds
    /// the dimension tree from `MDSCHEMA_LEVELS` rows whose
    /// `HIERARCHY_UNIQUE_NAME` matches. The server used to advertise
    /// `DEFAULT_HIERARCHY=[Product]` while every hierarchy/level said
    /// `[Product].[Product]`, so the dimension resolved to no hierarchy and no
    /// members — and Power Query stopped after metadata discovery instead of
    /// asking for members. This pins the three rowsets to one naming scheme.
    #[tokio::test]
    async fn default_hierarchy_resolves_across_dimensions_hierarchies_and_levels() {
        let dims = rowset_mc(&model(), "MDSCHEMA_DIMENSIONS", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        let hiers = rowset_mc(&model(), "MDSCHEMA_HIERARCHIES", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        let levels = rowset_mc(&model(), "MDSCHEMA_LEVELS", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();

        for dim in ["Product", "Time", "Store"] {
            let default_hierarchy = format!("<DEFAULT_HIERARCHY>[{dim}]</DEFAULT_HIERARCHY>");
            assert!(
                dims.contains(&default_hierarchy),
                "dimensions must advertise {dim}'s default hierarchy: {dims}"
            );
            assert!(
                hiers.contains(&format!(
                    "<HIERARCHY_UNIQUE_NAME>[{dim}]</HIERARCHY_UNIQUE_NAME>"
                )),
                "hierarchies must serve the default hierarchy name MSOLAP resolves: {hiers}"
            );
            assert!(
                levels.contains(&format!(
                    "<HIERARCHY_UNIQUE_NAME>[{dim}]</HIERARCHY_UNIQUE_NAME>"
                )),
                "levels must join to the same hierarchy: {levels}"
            );
        }

        // Two-segment level names, matching the oracle (`[Product].[Product
        // Family]`, not `[Product].[Product].[Product Family]`).
        assert!(
            levels.contains("<LEVEL_UNIQUE_NAME>[Product].[Product Family]</LEVEL_UNIQUE_NAME>"),
            "{levels}"
        );
        assert!(
            !levels.contains("[Product].[Product].["),
            "level names must not repeat the hierarchy segment: {levels}"
        );
    }

    /// ClickHouse types String columns as `Binary` in Arrow output, which is
    /// what left dimension fields empty in Excel when the reader dropped them:
    /// the connector answered real rows and `read_string` returned `""` for each
    /// one. Pins the Binary-column path end to end through `members()`.
    #[tokio::test]
    async fn binary_dimension_columns_read_as_members() {
        let xml = rowset(
            &model(),
            &BinaryMembersConnector,
            "MDSCHEMA_MEMBERS",
            &[
                ("CATALOG_NAME", "FoodMart"),
                ("CUBE_NAME", "Sales"),
                ("DIMENSION_NAME", "Product"),
            ],
        )
        .await
        .expect("MDSCHEMA_MEMBERS answered");
        for name in ["Drink", "Food", "Non-Consumable"] {
            assert!(
                xml.contains(&format!("<MEMBER_NAME>{name}</MEMBER_NAME>")),
                "binary member {name} missing: {xml}"
            );
            assert!(
                xml.contains(&format!(
                    "<MEMBER_UNIQUE_NAME>[Product].[{name}]</MEMBER_UNIQUE_NAME>"
                )),
                "bracketed member unique name {name} missing: {xml}"
            );
        }
        // The (All) root member and the two columns added to match the oracle.
        assert!(
            xml.contains("<MEMBER_NAME>All Products</MEMBER_NAME>"),
            "{xml}"
        );
        assert!(
            xml.contains("<MEMBER_UNIQUE_NAME>[Product].[All Products]</MEMBER_UNIQUE_NAME>"),
            "{xml}"
        );
        assert!(xml.contains("<MEMBER_TYPE>2</MEMBER_TYPE>"), "{xml}");
        assert!(
            xml.contains("<CHILDREN_CARDINALITY>3</CHILDREN_CARDINALITY>"),
            "{xml}"
        );
        assert!(xml.contains("<PARENT_COUNT>0</PARENT_COUNT>"), "{xml}");
        assert!(xml.contains("<DEPTH>0</DEPTH>"), "{xml}");
        // Leaf members sit one level below the root and name it as their parent.
        assert!(
            xml.contains("<PARENT_UNIQUE_NAME>[Product].[All Products]</PARENT_UNIQUE_NAME>"),
            "{xml}"
        );
        assert!(xml.contains("<DEPTH>1</DEPTH>"), "{xml}");
    }

    /// MSOLAP/Power Query join `MDSCHEMA_MEMBERS` to `MDSCHEMA_LEVELS`
    /// **by `LEVEL_UNIQUE_NAME`** (byte-identical) and resolve each member name
    /// as an MDX expression. A members rowset whose hierarchy/level/member
    /// segments are not fully bracketed cannot be joined to the (bracketed)
    /// levels rowset and each name is invalid MDX — the "Sales and Products
    /// show no members" symptom. This asserts identical, bracketed names on
    /// both sides, including the shared "(All)" root.
    #[tokio::test]
    async fn member_unique_names_are_bracketed_and_joinable_to_levels() {
        let rest = &[
            ("CATALOG_NAME", "FoodMart"),
            ("CUBE_NAME", "Sales"),
            ("DIMENSION_NAME", "Product"),
        ];
        let members = rowset(&model(), &BinaryMembersConnector, "MDSCHEMA_MEMBERS", rest)
            .await
            .expect("MDSCHEMA_MEMBERS answered");
        let levels = rowset(&model(), &MockConnector, "MDSCHEMA_LEVELS", rest)
            .await
            .expect("MDSCHEMA_LEVELS answered");

        for level_uname in ["[Product].[(All)]", "[Product].[Product Family]"] {
            assert!(
                levels.contains(&format!(
                    "<LEVEL_UNIQUE_NAME>{level_uname}</LEVEL_UNIQUE_NAME>"
                )),
                "levels rowset must advertise {level_uname} fully bracketed: {levels}"
            );
            assert!(
                members.contains(&format!(
                    "<LEVEL_UNIQUE_NAME>{level_uname}</LEVEL_UNIQUE_NAME>"
                )),
                "members LEVEL_UNIQUE_NAME must be byte-identical to the levels rowset \
                 (this is the client's join key) for {level_uname}: {members}"
            );
        }
    }

    #[tokio::test]
    async fn members_rowset_lists_measures() {
        let xml = rowset_mc(&model(), "MDSCHEMA_MEMBERS", &[("CUBE_NAME", "Sales")])
            .await
            .unwrap();
        assert!(
            xml.contains("<MEMBER_NAME>Unit Sales</MEMBER_NAME>"),
            "{xml}"
        );
        assert!(
            xml.contains("<MEMBER_UNIQUE_NAME>[Measures].[Unit Sales]</MEMBER_UNIQUE_NAME>"),
            "{xml}"
        );
    }

    /// `MDSCHEMA_MEMBERS`, column for column, as eMondrian serves it.
    const ORACLE_MEMBER_COLUMNS: [&str; 19] = [
        "CATALOG_NAME",
        "SCHEMA_NAME",
        "CUBE_NAME",
        "DIMENSION_UNIQUE_NAME",
        "HIERARCHY_UNIQUE_NAME",
        "LEVEL_UNIQUE_NAME",
        "LEVEL_NUMBER",
        "MEMBER_ORDINAL",
        "MEMBER_NAME",
        "MEMBER_UNIQUE_NAME",
        "MEMBER_TYPE",
        "MEMBER_GUID",
        "MEMBER_CAPTION",
        "CHILDREN_CARDINALITY",
        "PARENT_LEVEL",
        "PARENT_UNIQUE_NAME",
        "PARENT_COUNT",
        "TREE_OP",
        "DEPTH",
    ];

    /// `MDSCHEMA_MEASUREGROUP_DIMENSIONS`, column for column, as eMondrian
    /// serves it. Note the absence of `DIMENSION_IS_DEGENERATE`: it is an
    /// OLE DB column the oracle does not serve, and inventing columns is the
    /// same class of bug as omitting one.
    const ORACLE_MEASUREGROUP_DIMENSION_COLUMNS: [&str; 11] = [
        "CATALOG_NAME",
        "SCHEMA_NAME",
        "CUBE_NAME",
        "MEASUREGROUP_NAME",
        "MEASUREGROUP_CARDINALITY",
        "DIMENSION_UNIQUE_NAME",
        "DIMENSION_CARDINALITY",
        "DIMENSION_IS_VISIBLE",
        "DIMENSION_IS_FACT_DIMENSION",
        "DIMENSION_PATH",
        "DIMENSION_GRANULARITY",
    ];

    /// `DISCOVER_DATASOURCES`, column for column, as eMondrian serves it.
    const ORACLE_DATASOURCE_COLUMNS: [&str; 7] = [
        "DataSourceName",
        "DataSourceDescription",
        "URL",
        "DataSourceInfo",
        "ProviderName",
        "ProviderType",
        "AuthenticationMode",
    ];

    /// The `sql:field` names of a served rowset's outermost
    /// `xsd:complexType name="row"` sequence, in declaration order.
    ///
    /// Only the outer level: a rowset may nest a composite column
    /// (`DISCOVER_SCHEMA_ROWSETS.Restrictions` has `Name`/`Type` children) and
    /// those children are not row-level columns.
    fn declared_columns(xml: &str) -> Vec<String> {
        let start = xml.find("<xsd:complexType name=\"row\">").unwrap_or(0);
        let mut depth = 0i32;
        let mut cols = Vec::new();
        let mut rest = &xml[start..];
        while let Some(i) = rest.find('<') {
            let after = &rest[i..];
            if after.starts_with("<xsd:complexType") {
                depth += 1;
            } else if after.starts_with("</xsd:complexType") {
                depth -= 1;
            } else if depth == 1 && after.starts_with("<xsd:element") {
                let end = after.find('>').unwrap_or(after.len());
                let tag = &after[..end];
                if let Some(fi) = tag.find("sql:field=\"") {
                    let value = &tag[fi + "sql:field=\"".len()..];
                    let ve = value.find('"').unwrap_or(0);
                    cols.push(value[..ve].to_string());
                }
            }
            rest = &after[1..];
        }
        cols
    }

    /// Every `sql:field` name the schema declares anywhere, nested children
    /// included: the set a row is allowed to emit.
    fn declared_fields(xml: &str) -> Vec<String> {
        let mut cols = Vec::new();
        let mut rest = xml;
        while let Some(i) = rest.find("sql:field=\"") {
            let after = &rest[i + "sql:field=\"".len()..];
            let end = after.find('"').expect("unterminated sql:field");
            cols.push(after[..end].to_string());
            rest = &after[end..];
        }
        cols
    }

    /// Element names a single `<row>` emits, in order.
    fn row_elements(row: &str) -> Vec<String> {
        let mut names = Vec::new();
        let mut rest = row;
        while let Some(i) = rest.find('<') {
            let after = &rest[i + 1..];
            let end = match after.find(|c: char| c == '>' || c == '/' || c.is_whitespace()) {
                Some(e) => e,
                None => break,
            };
            let name = &after[..end];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                names.push(name.to_string());
            }
            rest = &after[end..];
        }
        names
    }

    /// Assert a served rowset is a byte-shape copy of the oracle: the same
    /// columns, declared in the same order, and nothing in a row that the
    /// schema does not declare.
    ///
    /// This is the invariant that was missing when Excel failed with "the
    /// schema of the store declared that a column never contain null values
    /// but a null value specified": `DISCOVER_DATASOURCES` omitted
    /// `ProviderType` and `AuthenticationMode`, which MSOLAP's own rowset
    /// store declares non-nullable, so the connection died while opening --
    /// before a single cube rowset was requested.
    fn assert_oracle_shape(xml: &str, oracle_columns: &[&str], label: &str) {
        let cols = declared_columns(xml);
        assert_eq!(
            cols,
            oracle_columns
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            "{label}: XSD columns must be the oracle's, in the oracle's order"
        );
        assert_rows_follow_xsd(xml, label);
        assert!(
            xml.contains("<row>"),
            "{label}: expected at least one row, got a schema only"
        );
    }

    /// Every element a row emits must be declared, and must appear in the
    /// order the rowset's own `xsd:sequence` declares.
    ///
    /// MSOLAP's rowset store reads a row **positionally** against the schema
    /// it was served, so an out-of-order element lands in the wrong column.
    /// `MDSCHEMA_LEVELS` emitted `DESCRIPTION` before
    /// `CUSTOM_ROLLUP_SETTINGS`, which fed an empty string to an `xsd:int`
    /// column and surfaced as "the schema of the store declared that a column
    /// never contain null values but a null value specified" the moment the
    /// pivot field list asked for levels.
    fn assert_rows_follow_xsd(xml: &str, label: &str) {
        let cols = declared_columns(xml);
        let declared = declared_fields(xml);
        for row in xml.split("<row>").skip(1) {
            let row = row.split("</row>").next().unwrap_or("");
            let mut last = 0usize;
            for name in row_elements(row) {
                assert!(
                    declared.contains(&name),
                    "{label}: row emits undeclared column {name}: {row}"
                );
                // A nested composite's children (`Restrictions` > `Name`) are
                // declared but are not row-level columns, so they take no part
                // in the sequence order.
                let pos = match cols.iter().position(|c| *c == name) {
                    Some(p) => p,
                    None => continue,
                };
                assert!(
                    pos >= last,
                    "{label}: {name} emitted out of xsd:sequence order: {row}"
                );
                last = pos;
            }
        }
    }

    /// The rowsets this server advertises and must therefore answer, in the
    /// oracle's order (see `advertised_rowsets_are_exactly_answerable_rowsets`).
    const SERVED_ROWSETS: &[&str] = &[
        "DBSCHEMA_CATALOGS",
        "DBSCHEMA_COLUMNS",
        "DBSCHEMA_PROVIDER_TYPES",
        "DBSCHEMA_SCHEMATA",
        "DBSCHEMA_SOURCE_TABLES",
        "DBSCHEMA_TABLES",
        "DBSCHEMA_TABLES_INFO",
        "DISCOVER_DATASOURCES",
        "DISCOVER_ENUMERATORS",
        "DISCOVER_KEYWORDS",
        "DISCOVER_LITERALS",
        "DISCOVER_PROPERTIES",
        "DISCOVER_SCHEMA_ROWSETS",
        "DISCOVER_XML_METADATA",
        "MDSCHEMA_ACTIONS",
        "MDSCHEMA_CUBES",
        "MDSCHEMA_DIMENSIONS",
        "MDSCHEMA_FUNCTIONS",
        "MDSCHEMA_HIERARCHIES",
        "MDSCHEMA_KPIS",
        "MDSCHEMA_LEVELS",
        "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
        "MDSCHEMA_MEASUREGROUPS",
        "MDSCHEMA_MEASURES",
        "MDSCHEMA_MEMBERS",
        "MDSCHEMA_PROPERTIES",
        "MDSCHEMA_SETS",
        "DISCOVER_CSDL_METADATA",
        "TMSCHEMA_MODELS",
        "TMSCHEMA_TABLES",
        "TMSCHEMA_COLUMNS",
        "TMSCHEMA_MEASURES",
        "TMSCHEMA_HIERARCHIES",
        "TMSCHEMA_LEVELS",
        "TMSCHEMA_RELATIONSHIPS",
        "TMSCHEMA_ROLES",
        "TMSCHEMA_PARTITIONS",
    ];

    /// The order check, applied to every rowset we serve rather than only the
    /// three with an oracle column list. This is the cheap test that would
    /// have caught the `DESCRIPTION` misplacement before Excel did.
    #[tokio::test]
    async fn every_served_rowset_emits_its_columns_in_xsd_order() {
        for rt in SERVED_ROWSETS {
            let xml = rowset(&model(), &BinaryMembersConnector, rt, &[])
                .await
                .unwrap_or_else(|e| panic!("{rt} did not answer: {e:?}"));
            assert_rows_follow_xsd(&xml, rt);
        }
    }

    #[tokio::test]
    async fn datasources_rowset_is_a_byte_shape_copy_of_the_oracle() {
        let xml = rowset_mc(&model(), "DISCOVER_DATASOURCES", &[])
            .await
            .unwrap();
        assert_oracle_shape(&xml, &ORACLE_DATASOURCE_COLUMNS, "DISCOVER_DATASOURCES");
        // MSOLAP uses ProviderType to pick the MDX dialect and
        // AuthenticationMode to decide whether to send credentials; an empty
        // value is as fatal as a missing one.
        assert!(xml.contains("<ProviderType>MDP</ProviderType>"), "{xml}");
        assert!(
            xml.contains("<AuthenticationMode>Authenticated</AuthenticationMode>"),
            "this server answers 401 with a Basic challenge, so it must not \
             advertise Unauthenticated: {xml}"
        );
    }

    #[tokio::test]
    async fn members_rowset_is_a_byte_shape_copy_of_the_oracle() {
        let xml = rowset(
            &model(),
            &BinaryMembersConnector,
            "MDSCHEMA_MEMBERS",
            &[("CUBE_NAME", "Sales"), ("DIMENSION_NAME", "Product")],
        )
        .await
        .unwrap();
        assert_oracle_shape(&xml, &ORACLE_MEMBER_COLUMNS, "MDSCHEMA_MEMBERS");
    }

    #[tokio::test]
    async fn measuregroup_dimensions_rowset_is_a_byte_shape_copy_of_the_oracle() {
        let xml = rowset_mc(
            &model(),
            "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
            &[("CUBE_NAME", "Sales")],
        )
        .await
        .unwrap();
        assert_oracle_shape(
            &xml,
            &ORACLE_MEASUREGROUP_DIMENSION_COLUMNS,
            "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
        );
    }

    #[tokio::test]
    async fn unknown_request_type_is_an_error() {
        assert!(rowset_mc(&model(), "MDSCHEMA_GOAT", &[]).await.is_err());
    }

    #[tokio::test]
    async fn unsupported_restriction_is_an_error() {
        assert!(rowset_mc(&model(), "MDSCHEMA_MEASURES", &[("BOGUS", "x")])
            .await
            .is_err());
    }

    #[tokio::test]
    async fn restriction_filters_cubes() {
        // Only one cube in the fixture; a wrong name must error, not
        // silently return the first cube.
        assert!(
            rowset_mc(&model(), "MDSCHEMA_MEASURES", &[("CUBE_NAME", "Nope")])
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn multi_catalog_discover_lists_and_filters_registered_catalogs() {
        let catalogs = ["FoodMart", "Finance"];
        let all_cats = rowset_with_catalogs(&model(), &catalogs, &MockConnector, "MDSCHEMA_CATALOGS", &[])
            .await
            .unwrap();
        assert!(all_cats.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"));
        assert!(all_cats.contains("<CATALOG_NAME>Finance</CATALOG_NAME>"));

        let filtered = rowset_with_catalogs(
            &model(),
            &catalogs,
            &MockConnector,
            "MDSCHEMA_CUBES",
            &[("CATALOG_NAME", "Finance")],
        )
        .await
        .unwrap();
        assert!(filtered.contains("<CATALOG_NAME>Finance</CATALOG_NAME>"));
        assert!(!filtered.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"));
    }

    #[tokio::test]
    async fn tabular_csdl_and_tmschema_discover_emit_valid_metadata() {
        let csdl = rowset_mc(&model(), "DISCOVER_CSDL_METADATA", &[("CATALOG_NAME", "FoodMart")])
            .await
            .unwrap();
        assert!(csdl.contains("EntityContainer"), "{csdl}");
        assert!(csdl.contains("bi:Measure"), "{csdl}");
        assert!(csdl.contains("bi:Hierarchy"), "{csdl}");

        let tables = rowset_mc(&model(), "TMSCHEMA_TABLES", &[])
            .await
            .unwrap();
        assert!(tables.contains("<Name>Sales</Name>"), "{tables}");
        assert!(tables.contains("<Name>Store</Name>"), "{tables}");

        let measures = rowset_mc(&model(), "TMSCHEMA_MEASURES", &[])
            .await
            .unwrap();
        assert!(measures.contains("<Name>Unit Sales</Name>"), "{measures}");

        let xml_meta = rowset_mc(
            &model(),
            "DISCOVER_XML_METADATA",
            &[("DatabaseID", "FoodMart")],
        )
        .await
        .unwrap();
        assert!(xml_meta.contains("<METADATA_TYPE>Database</METADATA_TYPE>"), "{xml_meta}");
    }
}
