//! Discover handler (Phase 3 Step 3.4).
//!
//! `MDSCHEMA_CUBES` / `MDSCHEMA_MEASURES` / `MDSCHEMA_DIMENSIONS` /
//! `MDSCHEMA_HIERARCHIES` / `MDSCHEMA_LEVELS` / `MDSCHEMA_MEMBERS` rowsets
//! served from [`SemanticModel`] â€” the catalog surface Excel browses before
//! it ever runs a query. Byte-shape follows the eMondrian oracle (see
//! `test-workspace/tests/xmla_compat.rs` Discover goldens): rowset XSD with
//! `sql:field` attributes, then `<row>` elements.
//!
//! Restrictions (`CUBE_NAME`, â€¦) filter rows; unknown request types are
//! [`DiscoverError::UnknownRequestType`]. Cardinalities and timestamps are
//! not statically known from the schema â€” they are reported as 0 / omitted
//! (Excel does not depend on them for pivot construction; the live values
//! are eMondrian/Mondrian-internal state, not schema facts).

use rolap_semantic::{Aggregation, Cube, SemanticModel};

/// Discover failures.
#[derive(Debug, thiserror::Error)]
pub enum DiscoverError {
    #[error("unknown Discover request type '{0}'")]
    UnknownRequestType(String),
    #[error("restriction '{0}' is not supported for this request type")]
    UnsupportedRestriction(String),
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
];

/// The one catalog this server serves. It has to agree everywhere the name
/// appears (`MDSCHEMA_*` rowsets, `MDSCHEMA_CATALOGS`, the CATALOG_NAME
/// restriction), because Excel matches the wizard's selection against the
/// cube rowsets by this exact string.
const CATALOG_NAME: &str = "FoodMart";

/// Schemas of the cube-scoped rowsets, for a request that matches nothing
/// (an unknown `CATALOG_NAME` restriction): MSOLAP parses a schema-only
/// rowset fine, and that is what the spec prescribes for "no such catalog".
fn schema_only(request_type: &str) -> Option<&'static str> {
    Some(match request_type {
        "MDSCHEMA_CUBES" => CUBES_XSD,
        "MDSCHEMA_MEASURES" => MEASURES_XSD,
        "MDSCHEMA_DIMENSIONS" => DIMENSIONS_XSD,
        "MDSCHEMA_HIERARCHIES" => HIERARCHIES_XSD,
        "MDSCHEMA_LEVELS" => LEVELS_XSD,
        "MDSCHEMA_MEMBERS" => MEMBERS_XSD,
        _ => return None,
    })
}

/// Build the rowset XML (inner `<root>` content) for `request_type`,
/// restricted by `restrictions` (name/value pairs).
pub fn rowset(
    model: &SemanticModel,
    request_type: &str,
    restrictions: &[(&str, &str)],
) -> Result<String, DiscoverError> {
    // These two describe the server, not a cube, so they are answered before any
    // cube is resolved. Excel sends DISCOVER_PROPERTIES first on every
    // connection; rejecting it there aborted the whole connection.
    if request_type == "DISCOVER_PROPERTIES" {
        // Zero property rows, using the schema shape MSOLAP accepts.
        //
        // The schema had to be settled first: a named `type="PropertyList"`
        // reference is rejected outright as "Unrecognized XSD type", and a
        // stray closing tag made the document malformed. With that fixed,
        // MSOLAP parses the response and then fails on the *content*, so the
        // remaining variable is what we put in the rows. This server has no
        // session-scoped properties to report, so an empty rowset is the honest
        // answer: a client that genuinely needs a property will say which one,
        // rather than failing inside a parser.
        return Ok(root(PROPERTIES_XSD, String::new()));
    }
    if request_type == "DISCOVER_DATASOURCES" {
        // The catalog name is a fixed part of this deployment, matching what
        // the MDSCHEMA_* rowsets already report.
        return Ok(root(DATASOURCES_XSD, datastores_rows(CATALOG_NAME)));
    }
    if request_type == "MDSCHEMA_CATALOGS" {
        // The XMLA-spec rowset behind Excel's database dropdown. One catalog
        // per deployment, same name the MDSCHEMA_* rowsets report; a
        // CATALOG_NAME restriction that names a different catalog correctly
        // yields an empty rowset rather than the name being ignored.
        if let Some((_, wanted)) = restrictions
            .iter()
            .find(|(k, _)| *k == "CATALOG_NAME")
            .filter(|(_, v)| *v != CATALOG_NAME)
        {
            let _ = wanted;
            return Ok(root(CATALOGS_XSD, String::new()));
        }
        return Ok(root(CATALOGS_XSD, catalogs_rows(CATALOG_NAME)));
    }
    if request_type == "DISCOVER_SCHEMA_ROWSETS" {
        // The spec's "what rowsets do you support" rowset. Excel sends it
        // during the wizard to work out which schema calls are worth making;
        // a fault here reads as "this server supports nothing" and the
        // wizard stops right after the database list.
        return Ok(root(SCHEMA_ROWSETS_XSD, schema_rowsets_rows()));
    }
    let cube_name = restrictions
        .iter()
        .find(|(k, _)| *k == "CUBE_NAME")
        .map(|(_, v)| v.to_string());
    // `CATALOG_NAME` is the restriction Excel uses on every cube-scoped
    // rowset once the user picks a database in the connection wizard
    // (database list -> cube list), and it is the spec's primary
    // restriction alongside `CUBE_NAME`. This server serves exactly one
    // catalog, so a different name matches nothing - an empty rowset, not
    // an error, is what the spec prescribes.
    if let Some((_, catalog)) = restrictions.iter().find(|(k, _)| *k == "CATALOG_NAME") {
        if *catalog != CATALOG_NAME {
            let schema = schema_only(request_type)
                .ok_or_else(|| DiscoverError::UnknownRequestType(request_type.to_string()))?;
            return Ok(root(schema, String::new()));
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
                | "DIMENSION_NAME"
                | "HIERARCHY_NAME"
                | "LEVEL_UNIQUE_NAME"
                | "MEMBER_UNIQUE_NAME"
                | "TREE_OP"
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
    let mut out = String::new();
    out.push_str("<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:rowset\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:EX=\"urn:schemas-microsoft-com:xml-analysis:exception\">\n");
    match request_type {
        "MDSCHEMA_CUBES" => cubes(&mut out, cube),
        "MDSCHEMA_MEASURES" => measures(&mut out, cube),
        "MDSCHEMA_DIMENSIONS" => dimensions(&mut out, cube),
        "MDSCHEMA_HIERARCHIES" => hierarchies(&mut out, cube),
        "MDSCHEMA_LEVELS" => levels(&mut out, cube),
        "MDSCHEMA_MEMBERS" => members(&mut out, cube),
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
/// `PropertyList` and `Property` are declared as *inline* anonymous complex
/// types. Referencing them by name - `<xsd:element name="PropertyList"
/// type="PropertyList"/>` - makes MSOLAP fail the whole response with
/// "Unrecognized XSD type of 'PropertyList' found on the element", pointing at
/// `root/schema/complexType/sequence`. Its XSD walker resolves the named `row`
/// type but has no entry for the other two, so the nesting is spelled out where
/// it is used instead.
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
    <xsd:element name="PropertyList">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="Property" minOccurs="0" maxOccurs="unbounded">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element sql:field="PROPERTY_NAME" name="PROPERTY_NAME" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="PROPERTY_VALUE" name="PROPERTY_VALUE" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="PROPERTY_DESCRIPTION" name="PROPERTY_DESCRIPTION" type="xsd:string" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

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
    <xsd:element sql:field="ProviderDataSource" name="ProviderDataSource" type="xsd:string" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// Catalog enumeration, so a client can pick a data source.
fn datastores_rows(catalog: &str) -> String {
    let mut out = String::new();
    row_open(&mut out);
    field(&mut out, "DataSourceName", catalog);
    field(&mut out, "DataSourceDescription", "rolap-server catalog");
    field(&mut out, "URL", "/xmla");
    field(&mut out, "DataSourceInfo", "rolap");
    field(&mut out, "ProviderName", "MSOLAP");
    field(&mut out, "ProviderDataSource", "rolap-server");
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

/// Schema for the `DISCOVER_SCHEMA_ROWSETS` rowset (the spec's three
/// columns).
const SCHEMA_ROWSETS_XSD: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset" elementFormDefault="qualified">
    <xsd:element name="root">
    <xsd:complexType>
    <xsd:sequence>
    <xsd:element name="row" type="row" minOccurs="0" maxOccurs="unbounded"/>
    </xsd:sequence>
    </xsd:complexType>
    </xsd:element>
    <xsd:complexType name="row">
    <xsd:sequence>
    <xsd:element sql:field="RestrictionsName" name="RestrictionsName" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="SchemaName" name="SchemaName" type="xsd:string" minOccurs="0"/>
    <xsd:element sql:field="Restrictions" name="Restrictions" type="xsd:any" minOccurs="0"/>
    </xsd:sequence>
    </xsd:complexType>
</xsd:schema>
"#;

/// One row per rowset this server serves. The restriction list per rowset is
/// what lets Excel decide it may send `CATALOG_NAME`/`CUBE_NAME` (and the
/// dimension/hierarchy ones for the member list).
fn schema_rowsets_rows() -> String {
    let cube_scoped = "<Restrictions>CATALOG_NAME,CUBE_NAME,DIMENSION_NAME,HIERARCHY_NAME,LEVEL_UNIQUE_NAME,MEMBER_UNIQUE_NAME,TREE_OP</Restrictions>";
    let mut out = String::new();
    for name in [
        "DISCOVER_PROPERTIES",
        "DISCOVER_DATASOURCES",
        "DISCOVER_SCHEMA_ROWSETS",
    ] {
        out.push_str(&format!(
            "<row><RestrictionsName/><SchemaName>{name}</SchemaName></row>\n"
        ));
    }
    for name in [
        "MDSCHEMA_CATALOGS",
        "MDSCHEMA_CUBES",
        "MDSCHEMA_MEASURES",
        "MDSCHEMA_DIMENSIONS",
        "MDSCHEMA_HIERARCHIES",
        "MDSCHEMA_LEVELS",
        "MDSCHEMA_MEMBERS",
    ] {
        out.push_str(&format!(
            "<row><RestrictionsName>CATALOG_NAME,CUBE_NAME</RestrictionsName><SchemaName>{name}</SchemaName><Restrictions>{cube_scoped}</Restrictions></row>\n"
        ));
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

fn cubes(out: &mut String, cube: &Cube) {
    out.push_str(CUBES_XSD);
    row_open(out);
    field(out, "CATALOG_NAME", "FoodMart");
    field(out, "SCHEMA_NAME", "FoodMart");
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

fn measures(out: &mut String, cube: &Cube) {
    out.push_str(MEASURES_XSD);
    for m in &cube.measures {
        row_open(out);
        field(out, "CATALOG_NAME", "FoodMart");
        field(out, "SCHEMA_NAME", "FoodMart");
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
        field(out, "MEASURE_IS_VISIBLE", "true");
        field(out, "MEASUREGROUP_NAME", &cube.name);
        field(out, "MEASURE_DISPLAY_FOLDER", "");
        field_opt(out, "DEFAULT_FORMAT_STRING", None);
        field(out, "CUBE_SOURCE", "1");
        field(out, "MEASURE_VISIBILITY", "1");
        out.push_str("</row>\n");
    }
}

fn dimensions(out: &mut String, cube: &Cube) {
    out.push_str(DIMENSIONS_XSD);
    let mut ordinal = 0u32;
    // Measures dimension first (eMondrian convention: ordinal 0).
    row_open(out);
    field(out, "CATALOG_NAME", "FoodMart");
    field(out, "SCHEMA_NAME", "FoodMart");
    field(out, "CUBE_NAME", &cube.name);
    field(out, "DIMENSION_NAME", "Measures");
    field(out, "DIMENSION_UNIQUE_NAME", "[Measures]");
    field(out, "DIMENSION_CAPTION", "Measures");
    field(out, "DIMENSION_ORDINAL", "0");
    field(out, "DIMENSION_TYPE", "2");
    field(out, "DIMENSION_CARDINALITY", "0");
    field(out, "DEFAULT_HIERARCHY", "[Measures]");
    field_opt(out, "DESCRIPTION", None);
    field(out, "IS_VIRTUAL", "false");
    field(out, "IS_READWRITE", "false");
    field(out, "DIMENSION_UNIQUE_SETTINGS", "0");
    field_opt(out, "DIMENSION_MASTER_UNIQUE_NAME", None);
    field_opt(out, "DIMENSION_IS_VISIBLE", None);
    field_opt(out, "HIERARCHIES", None);
    out.push_str("</row>\n");
    for d in &cube.dimensions {
        ordinal += 1;
        row_open(out);
        field(out, "CATALOG_NAME", "FoodMart");
        field(out, "SCHEMA_NAME", "FoodMart");
        field(out, "CUBE_NAME", &cube.name);
        field(out, "DIMENSION_NAME", &d.name);
        field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", d.name));
        field(out, "DIMENSION_CAPTION", &d.name);
        field(out, "DIMENSION_ORDINAL", &ordinal.to_string());
        field(out, "DIMENSION_TYPE", "3");
        field(out, "DIMENSION_CARDINALITY", "0");
        field(out, "DEFAULT_HIERARCHY", &format!("[{}]", d.name));
        field_opt(out, "DESCRIPTION", None);
        field(out, "IS_VIRTUAL", "false");
        field(out, "IS_READWRITE", "false");
        field(out, "DIMENSION_UNIQUE_SETTINGS", "0");
        field_opt(out, "DIMENSION_MASTER_UNIQUE_NAME", None);
        field_opt(out, "DIMENSION_IS_VISIBLE", None);
        field_opt(out, "HIERARCHIES", None);
        out.push_str("</row>\n");
    }
}

fn hierarchies(out: &mut String, cube: &Cube) {
    out.push_str(HIERARCHIES_XSD);
    for d in &cube.dimensions {
        for h in &d.hierarchies {
            row_open(out);
            field(out, "CATALOG_NAME", "FoodMart");
            field(out, "SCHEMA_NAME", "FoodMart");
            field(out, "CUBE_NAME", &cube.name);
            field(out, "DIMENSION_NAME", &d.name);
            field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", d.name));
            field(out, "HIERARCHY_NAME", &h.name);
            field(
                out,
                "HIERARCHY_UNIQUE_NAME",
                &format!("[{}].[{}]", d.name, h.name),
            );
            field(out, "HIERARCHY_CAPTION", &h.name);
            field(out, "HIERARCHY_ORDINAL", "0");
            field(out, "HIERARCHY_CARDINALITY", "0");
            field(out, "DEFAULT_HIERARCHY", "false");
            field_opt(out, "DESCRIPTION", None);
            field(out, "HIERARCHY_IS_VISIBLE", "true");
            field(out, "HIERARCHY_DISPLAY_FOLDER", "");
            field(out, "INSTANCE_SELECTION", "0");
            out.push_str("</row>\n");
        }
    }
}

fn levels(out: &mut String, cube: &Cube) {
    out.push_str(LEVELS_XSD);
    for d in &cube.dimensions {
        for h in &d.hierarchies {
            for (i, l) in h.levels.iter().enumerate() {
                row_open(out);
                field(out, "CATALOG_NAME", "FoodMart");
                field(out, "SCHEMA_NAME", "FoodMart");
                field(out, "CUBE_NAME", &cube.name);
                field(out, "DIMENSION_NAME", &d.name);
                field(out, "DIMENSION_UNIQUE_NAME", &format!("[{}]", d.name));
                field(out, "HIERARCHY_NAME", &h.name);
                field(
                    out,
                    "HIERARCHY_UNIQUE_NAME",
                    &format!("[{}].[{}]", d.name, h.name),
                );
                field(out, "LEVEL_NAME", &l.name);
                field(
                    out,
                    "LEVEL_UNIQUE_NAME",
                    &format!("[{}].[{}].[{}]", d.name, h.name, l.name),
                );
                field(out, "LEVEL_CAPTION", &l.name);
                field(out, "LEVEL_NUMBER", &i.to_string());
                field(out, "LEVEL_CARDINALITY", "0");
                field(out, "LEVEL_TYPE", "0");
                field_opt(out, "DESCRIPTION", None);
                field(out, "CUSTOM_ROLLUP_SETTINGS", "0");
                field(out, "LEVEL_UNIQUE_SETTINGS", "0");
                field(out, "LEVEL_IS_VISIBLE", "true");
                field(out, "ORDERING", "0");
                field(out, "DBTYPE", "130");
                field(out, "LEVEL_NAME_SQL", "");
                field(out, "LEVEL_KEY_SQL", &l.column);
                field(out, "LEVEL_UNIQUE_NAME_SQL", "");
                field(out, "LEVEL_DBTYPE", "130");
                out.push_str("</row>\n");
            }
        }
    }
}

fn members(out: &mut String, cube: &Cube) {
    out.push_str(MEMBERS_XSD);
    // Member enumeration needs a live query (cardinality is data, not
    // schema). v1 serves the measure members only â€” the set Excel needs
    // to populate the Measures area without a query.
    for m in &cube.measures {
        row_open(out);
        field(out, "CATALOG_NAME", "FoodMart");
        field(out, "SCHEMA_NAME", "FoodMart");
        field(out, "CUBE_NAME", &cube.name);
        field(out, "DIMENSION_NAME", "Measures");
        field(out, "DIMENSION_UNIQUE_NAME", "[Measures]");
        field(out, "HIERARCHY_NAME", "Measures");
        field(out, "HIERARCHY_UNIQUE_NAME", "[Measures]");
        field(out, "LEVEL_NAME", "MeasuresLevel");
        field(out, "LEVEL_UNIQUE_NAME", "[Measures].[MeasuresLevel]");
        field(out, "LEVEL_NUMBER", "0");
        field(out, "MEMBER_NAME", &m.name);
        field(
            out,
            "MEMBER_UNIQUE_NAME",
            &format!("[Measures].[{}]", m.name),
        );
        field(out, "MEMBER_CAPTION", &m.name);
        field(out, "MEMBER_TYPE", "1");
        field(out, "MEMBER_ORDINAL", "0");
        field(out, "CHILDREN_CARDINALITY", "0");
        field(out, "PARENT_LEVEL", "0");
        field(out, "MEMBER_KEY", &m.name);
        field(out, "IS_PLACEHOLDER", "false");
        field(out, "IS_DATAMEMBER", "false");
        out.push_str("</row>\n");
    }
}

// â”€â”€ Rowset XSDs (field order mirrors eMondrian's; Excel validates) â”€â”€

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
<xsd:element sql:field="DIMENSION_NAME" name="DIMENSION_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_NAME" name="HIERARCHY_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_UNIQUE_NAME" name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_CAPTION" name="HIERARCHY_CAPTION" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_ORDINAL" name="HIERARCHY_ORDINAL" type="xsd:unsignedInt"/>
<xsd:element sql:field="HIERARCHY_CARDINALITY" name="HIERARCHY_CARDINALITY" type="xsd:unsignedInt"/>
<xsd:element sql:field="DEFAULT_HIERARCHY" name="DEFAULT_HIERARCHY" type="xsd:boolean"/>
<xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="HIERARCHY_IS_VISIBLE" name="HIERARCHY_IS_VISIBLE" type="xsd:boolean"/>
<xsd:element sql:field="HIERARCHY_DISPLAY_FOLDER" name="HIERARCHY_DISPLAY_FOLDER" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="INSTANCE_SELECTION" name="INSTANCE_SELECTION" type="xsd:unsignedInt"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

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
<xsd:element sql:field="DIMENSION_NAME" name="DIMENSION_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_NAME" name="HIERARCHY_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_UNIQUE_NAME" name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_NAME" name="LEVEL_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_UNIQUE_NAME" name="LEVEL_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_CAPTION" name="LEVEL_CAPTION" type="xsd:string"/>
<xsd:element sql:field="LEVEL_NUMBER" name="LEVEL_NUMBER" type="xsd:unsignedInt"/>
<xsd:element sql:field="LEVEL_CARDINALITY" name="LEVEL_CARDINALITY" type="xsd:unsignedInt"/>
<xsd:element sql:field="LEVEL_TYPE" name="LEVEL_TYPE" type="xsd:unsignedInt"/>
<xsd:element sql:field="DESCRIPTION" name="DESCRIPTION" type="xsd:string" minOccurs="0"/>
<xsd:element sql:field="CUSTOM_ROLLUP_SETTINGS" name="CUSTOM_ROLLUP_SETTINGS" type="xsd:unsignedInt"/>
<xsd:element sql:field="LEVEL_UNIQUE_SETTINGS" name="LEVEL_UNIQUE_SETTINGS" type="xsd:unsignedInt"/>
<xsd:element sql:field="LEVEL_IS_VISIBLE" name="LEVEL_IS_VISIBLE" type="xsd:boolean"/>
<xsd:element sql:field="ORDERING" name="ORDERING" type="xsd:unsignedInt"/>
<xsd:element sql:field="DBTYPE" name="DBTYPE" type="xsd:unsignedShort"/>
<xsd:element sql:field="LEVEL_NAME_SQL" name="LEVEL_NAME_SQL" type="xsd:string"/>
<xsd:element sql:field="LEVEL_KEY_SQL" name="LEVEL_KEY_SQL" type="xsd:string"/>
<xsd:element sql:field="LEVEL_UNIQUE_NAME_SQL" name="LEVEL_UNIQUE_NAME_SQL" type="xsd:string"/>
<xsd:element sql:field="LEVEL_DBTYPE" name="LEVEL_DBTYPE" type="xsd:unsignedShort"/>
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
<xsd:element sql:field="DIMENSION_NAME" name="DIMENSION_NAME" type="xsd:string"/>
<xsd:element sql:field="DIMENSION_UNIQUE_NAME" name="DIMENSION_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_NAME" name="HIERARCHY_NAME" type="xsd:string"/>
<xsd:element sql:field="HIERARCHY_UNIQUE_NAME" name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_NAME" name="LEVEL_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_UNIQUE_NAME" name="LEVEL_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="LEVEL_NUMBER" name="LEVEL_NUMBER" type="xsd:unsignedInt"/>
<xsd:element sql:field="MEMBER_NAME" name="MEMBER_NAME" type="xsd:string"/>
<xsd:element sql:field="MEMBER_UNIQUE_NAME" name="MEMBER_UNIQUE_NAME" type="xsd:string"/>
<xsd:element sql:field="MEMBER_CAPTION" name="MEMBER_CAPTION" type="xsd:string"/>
<xsd:element sql:field="MEMBER_TYPE" name="MEMBER_TYPE" type="xsd:int"/>
<xsd:element sql:field="MEMBER_ORDINAL" name="MEMBER_ORDINAL" type="xsd:unsignedInt"/>
<xsd:element sql:field="CHILDREN_CARDINALITY" name="CHILDREN_CARDINALITY" type="xsd:unsignedInt"/>
<xsd:element sql:field="PARENT_LEVEL" name="PARENT_LEVEL" type="xsd:unsignedInt"/>
<xsd:element sql:field="MEMBER_KEY" name="MEMBER_KEY" type="xsd:string"/>
<xsd:element sql:field="IS_PLACEHOLDER" name="IS_PLACEHOLDER" type="xsd:boolean"/>
<xsd:element sql:field="IS_DATAMEMBER" name="IS_DATAMEMBER" type="xsd:boolean"/>
</xsd:sequence>
</xsd:complexType>
</xsd:schema>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> SemanticModel {
        let text = include_str!("../../../crates/rolap-ir/tests/fixtures/foodmart.yaml");
        SemanticModel::load_str(text, "foodmart.yaml").unwrap()
    }

    #[test]
    fn cubes_rowset_has_sales() {
        let xml = rowset(&model(), "MDSCHEMA_CUBES", &[]).unwrap();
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
    #[test]
    fn mdschema_catalogs_rowset_lists_the_catalog() {
        let xml = rowset(&model(), "MDSCHEMA_CATALOGS", &[]).unwrap();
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
    #[test]
    fn mdschema_cubes_accepts_catalog_name_restriction() {
        let xml = rowset(&model(), "MDSCHEMA_CUBES", &[("CATALOG_NAME", "FoodMart")]).unwrap();
        assert!(xml.contains("<CUBE_NAME>"), "{xml}");
    }

    /// A `CATALOG_NAME` naming a catalog this server does not serve matches
    /// nothing: an empty rowset with the schema intact, the way the XMLA
    /// spec prescribes, so Excel shows an empty list instead of an error.
    #[test]
    fn mdschema_cubes_unknown_catalog_restriction_yields_no_rows() {
        let xml = rowset(&model(), "MDSCHEMA_CUBES", &[("CATALOG_NAME", "Sales")]).unwrap();
        assert!(xml.contains(r#"schema"#), "{xml}");
        assert!(!xml.contains("<row>"), "{xml}");
    }

    /// `MDSCHEMA_CATALOGS` is not cube-scoped, so it must be answered before
    /// the CUBE_NAME restriction gate rejects an unrelated restriction.
    #[test]
    fn mdschema_catalogs_ignores_unrelated_restrictions() {
        let xml = rowset(
            &model(),
            "MDSCHEMA_CATALOGS",
            &[("CATALOG_NAME", "FoodMart")],
        )
        .unwrap();
        assert!(
            xml.contains("<CATALOG_NAME>FoodMart</CATALOG_NAME>"),
            "{xml}"
        );
    }

    /// A restriction naming a catalog this server does not have answers with
    /// an empty rowset, the way the MDSCHEMA_* rowsets treat an unknown cube.
    #[test]
    fn mdschema_catalogs_filters_unknown_catalog_name() {
        let xml = rowset(&model(), "MDSCHEMA_CATALOGS", &[("CATALOG_NAME", "Sales")]).unwrap();
        assert!(!xml.contains("<row>"), "{xml}");
    }

    /// `DISCOVER_SCHEMA_ROWSETS` is the spec's way for a client to learn
    /// which rowsets a provider supports. Excel sends it during the wizard,
    /// and a fault here reads as "this server supports nothing", which stops
    /// the wizard right after the database list.
    #[test]
    fn discover_schema_rowsets_lists_the_supported_rowsets() {
        let xml = rowset(&model(), "DISCOVER_SCHEMA_ROWSETS", &[]).unwrap();
        assert!(xml.contains("DISCOVER_DATASOURCES"), "{xml}");
        assert!(xml.contains("MDSCHEMA_CATALOGS"), "{xml}");
        assert!(xml.contains("MDSCHEMA_MEMBERS"), "{xml}");
        // It also declares which restrictions each rowset accepts, which is
        // what tells Excel that CATALOG_NAME/CUBE_NAME are safe to send.
        assert!(xml.contains("RestrictionsName"), "{xml}");
    }

    /// Excel restricts `MDSCHEMA_MEMBERS` by dimension and hierarchy (one
    /// request per cube field in the pivot field list). The restriction gate
    /// used to fault on those, so the field list never filled.
    #[test]
    fn mdschema_members_accepts_dimension_and_hierarchy_restrictions() {
        let xml = rowset(
            &model(),
            "MDSCHEMA_MEMBERS",
            &[
                ("CATALOG_NAME", "FoodMart"),
                ("CUBE_NAME", "Sales"),
                ("DIMENSION_NAME", "Product"),
                ("HIERARCHY_NAME", "Brand"),
            ],
        )
        .unwrap();
        assert!(xml.contains("<MEMBER_UNIQUE_NAME>"), "{xml}");
    }

    // MSOLAP's XSD walker resolves the named `row` type but reports
    // "Unrecognized XSD type of 'PropertyList'" for a named reference to
    // `PropertyList`, which rejects the entire response. Both nested elements
    // must therefore declare their type inline.
    #[test]
    // Every rowset is hand-built string concatenation, so an unbalanced tag is
    // easy to introduce and invisible to substring assertions - a stray
    // `</xsd:complexType>` only fails once a real parser reads it. Excel
    // reported exactly that ("XML parsing failed at line 34 ... name in the end
    // tag must match"), so actually parse each rowset here.
    fn every_rowset_is_well_formed_xml() {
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
            let xml = rowset(&model(), request_type, &[]).unwrap();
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

    // MSOLAP now parses the response and schema correctly and fails on the
    // content, so report no properties. This is also the honest answer: the
    // server has no session-scoped properties to expose.
    #[test]
    fn discover_properties_returns_no_rows() {
        let xml = rowset(&model(), "DISCOVER_PROPERTIES", &[]).unwrap();
        assert!(xml.contains("<root"), "{xml}");
        assert!(
            !xml.contains("<row>"),
            "no property rows are reported: {xml}"
        );
        // The schema stays, and keeps the shape MSOLAP accepts.
        assert!(
            !xml.contains("type=\"PropertyList\""),
            "a named PropertyList type is rejected outright: {xml}"
        );
        assert!(
            xml.contains("<xsd:element name=\"PropertyList\">"),
            "PropertyList must still be declared inline: {xml}"
        );
    }

    #[test]
    fn properties_nesting_is_declared_inline_not_by_name() {
        // The schema literal is indented for readability, so compare against a
        // whitespace-collapsed copy rather than depending on the layout.
        let xml = rowset(&model(), "DISCOVER_PROPERTIES", &[]).unwrap();
        let flat = xml.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            !xml.contains("type=\"PropertyList\""),
            "a named PropertyList type makes MSOLAP reject the response: {xml}"
        );
        assert!(
            !xml.contains("type=\"Property\""),
            "a named Property type makes MSOLAP reject the response: {xml}"
        );
        assert!(
            flat.contains("<xsd:element name=\"PropertyList\"> <xsd:complexType> <xsd:sequence>"),
            "PropertyList must carry an inline complexType: {xml}"
        );
        assert!(
            flat.contains(
                "<xsd:element name=\"Property\" minOccurs=\"0\" maxOccurs=\"unbounded\"> \
                 <xsd:complexType> <xsd:sequence>"
            ),
            "Property must carry an inline complexType: {xml}"
        );
    }

    #[test]
    fn properties_nesting_stays_declared_inline() {
        let xml = rowset(&model(), "DISCOVER_PROPERTIES", &[]).unwrap();
        // With no rows, the nesting survives only in the schema, as an inline
        // element declaration.
        assert!(
            xml.contains("name=\"PropertyList\""),
            "schema keeps the inline PropertyList: {xml}"
        );
    }

    #[test]
    fn discover_datasources_lists_the_catalog() {
        let xml = rowset(&model(), "DISCOVER_DATASOURCES", &[]).unwrap();
        assert!(xml.contains("<DataSourceName>"), "{xml}");
    }

    #[test]
    fn measures_rowset_lists_fixture_measures() {
        let xml = rowset(&model(), "MDSCHEMA_MEASURES", &[("CUBE_NAME", "Sales")]).unwrap();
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

    #[test]
    fn dimensions_rowset_measures_first() {
        let xml = rowset(&model(), "MDSCHEMA_DIMENSIONS", &[("CUBE_NAME", "Sales")]).unwrap();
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
    }

    #[test]
    fn hierarchies_and_levels_rowsets() {
        let h = rowset(&model(), "MDSCHEMA_HIERARCHIES", &[("CUBE_NAME", "Sales")]).unwrap();
        assert!(
            h.contains("<HIERARCHY_NAME>Calendar</HIERARCHY_NAME>"),
            "{h}"
        );
        assert!(
            h.contains("<HIERARCHY_UNIQUE_NAME>[Time].[Calendar]</HIERARCHY_UNIQUE_NAME>"),
            "{h}"
        );
        let l = rowset(&model(), "MDSCHEMA_LEVELS", &[("CUBE_NAME", "Sales")]).unwrap();
        assert!(l.contains("<LEVEL_NAME>Year</LEVEL_NAME>"), "{l}");
        assert!(
            l.contains("<LEVEL_UNIQUE_NAME>[Time].[Calendar].[Year]</LEVEL_UNIQUE_NAME>"),
            "{l}"
        );
        assert!(l.contains("<LEVEL_KEY_SQL>the_year</LEVEL_KEY_SQL>"), "{l}");
    }

    #[test]
    fn members_rowset_lists_measures() {
        let xml = rowset(&model(), "MDSCHEMA_MEMBERS", &[("CUBE_NAME", "Sales")]).unwrap();
        assert!(
            xml.contains("<MEMBER_NAME>Unit Sales</MEMBER_NAME>"),
            "{xml}"
        );
        assert!(
            xml.contains("<MEMBER_UNIQUE_NAME>[Measures].[Unit Sales]</MEMBER_UNIQUE_NAME>"),
            "{xml}"
        );
    }

    #[test]
    fn unknown_request_type_is_an_error() {
        assert!(rowset(&model(), "MDSCHEMA_GOAT", &[]).is_err());
    }

    #[test]
    fn unsupported_restriction_is_an_error() {
        assert!(rowset(&model(), "MDSCHEMA_MEASURES", &[("BOGUS", "x")]).is_err());
    }

    #[test]
    fn restriction_filters_cubes() {
        // Only one cube in the fixture; a wrong name must error, not
        // silently return the first cube.
        assert!(rowset(&model(), "MDSCHEMA_MEASURES", &[("CUBE_NAME", "Nope")]).is_err());
    }
}
