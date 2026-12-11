// OlapAssist Power BI DirectQuery Custom Connector (Power Query M)
// Connects Power BI Desktop & On-Premises Data Gateway to OlapAssist over
// PostgreSQL DirectQuery (`:5433`) or Arrow Flight SQL ODBC / ADBC (`:8815`).
section OlapAssist;

[DataSource.Kind = "OlapAssist", Publish = "OlapAssist.Publish"]
shared OlapAssist.Contents = Value.ReplaceType(OlapAssistImpl, OlapAssistType);

OlapAssistType = type function (
    host as (type text meta [
        Documentation.FieldCaption = "Server Host",
        Documentation.FieldDescription = "OlapAssist host name or IP (e.g. 127.0.0.1)",
        Documentation.SampleValues = { "127.0.0.1" }
    ]),
    optional port as (type number meta [
        Documentation.FieldCaption = "Port",
        Documentation.FieldDescription = "Flight SQL port (default 8815) or PG-Wire port (5433)",
        Documentation.SampleValues = { 8815, 5433 }
    ]),
    optional catalog as (type text meta [
        Documentation.FieldCaption = "Catalog",
        Documentation.FieldDescription = "Semantic catalog name (e.g. FoodMart)",
        Documentation.SampleValues = { "FoodMart" }
    ]),
    optional useFlightSql as (type logical meta [
        Documentation.FieldCaption = "Use Arrow Flight SQL (DirectQuery)",
        Documentation.FieldDescription = "When true connects via Arrow Flight SQL ODBC/ADBC; when false uses PostgreSQL DirectQuery",
        Documentation.AllowedValues = { true, false }
    ])
) as table meta [
    Documentation.Name = "OlapAssist Semantic Engine (DirectQuery)",
    Documentation.LongDescription = "Query OlapAssist semantic cubes in DirectQuery mode with enforced server-side RBAC & ADR-0001 row-level security."
];

OlapAssistImpl = (host as text, optional port as nullable number, optional catalog as nullable text, optional useFlightSql as nullable logical) as table =>
    let
        UseFlight = if useFlightSql = null then true else useFlightSql,
        ResolvedPort = if port <> null then port else if UseFlight then 8815 else 5433,
        ResolvedCatalog = if catalog <> null and Text.Trim(catalog) <> "" then Text.Trim(catalog) else "FoodMart",
        EndpointAddress = host & ":" & Number.ToText(ResolvedPort),
        Creds = Extension.CurrentCredential(),
        NavTable =
            if UseFlight then
                let
                    ConnStr = [
                        Driver = "Apache Arrow Flight SQL ODBC Driver",
                        Host = host,
                        Port = ResolvedPort,
                        useEncryption = if Creds[AuthenticationKind]? = "OAuth" or ResolvedPort = 8443 then "true" else "false",
                        token = Creds[access_token]?
                    ],
                    Source = Odbc.DataSource(ConnStr, [
                        HierarchicalNavigation = true,
                        SqlCapabilities = [
                            Sql92Conformance = 8,
                            SupportsTop = false,
                            LimitClauseKind = LimitClauseKind.Limit
                        ]
                    ])
                in
                    Source
            else
                PostgreSQL.Database(EndpointAddress, ResolvedCatalog)
    in
        NavTable;

OlapAssist = [
    TestConnection = (dataSourcePath) =>
        let
            json = Json.Document(dataSourcePath),
            host = json[host],
            port = json[port]?
        in
            { "OlapAssist.Contents", host, port },
    Authentication = [
        UsernamePassword = [],
        OAuth = [
            StartLogin = (dataSourcePath, state, display) =>
                error Error.Record(
                    "OAuthConfigurationRequired",
                    "Configure your IdP OAuth authorize/token URLs or select Basic / Bearer credential mode (see packaging/powerbi/README.md)."
                ),
            FinishLogin = (context, callbackUri, state) =>
                error Error.Record("OAuthConfigurationRequired", "IdP OAuth callback not configured.")
        ]
    ],
    Label = "OlapAssist Semantic Engine"
];

OlapAssist.Publish = [
    Beta = false,
    Category = "Database",
    ButtonText = { "OlapAssist Semantic Engine", "Connect to OlapAssist DirectQuery" },
    LearnMoreUrl = "https://olapassist.dev/docs/powerbi-directquery"
];
