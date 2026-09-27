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
];

/// Build the rowset XML (inner `<root>` content) for `request_type`,
/// restricted by `restrictions` (name/value pairs).
pub fn rowset(
    model: &SemanticModel,
    request_type: &str,
    restrictions: &[(&str, &str)],
) -> Result<String, DiscoverError> {
    let cube_name = restrictions
        .iter()
        .find(|(k, _)| *k == "CUBE_NAME")
        .map(|(_, v)| v.to_string());
    for (k, _) in restrictions {
        if *k != "CUBE_NAME" {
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
    // schema). v1 serves the measure members only — the set Excel needs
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
