//! MDDataSet XML encoder (Phase 3 Step 3.4).
//!
//! Cellset â†’ strict XMLA `MDDataSet` XML (axes, slicer, cell data with
//! `FmtValue`/`Value` typing), byte-shape compatible where Excel is picky.
//! Golden-tested against the eMondrian oracle in
//! `test-workspace/tests/xmla_compat.rs`. See `PLAN.md` Step 3.4 and
//! `SPEC.md` Â§1.4.
//!
//! Layout mirrors eMondrian's `TupleFormat` Execute response:
//! - `<Axes>` in axis order (Axis0, Axis1, â€¦), each `<Tuples>` with one
//!   `<Tuple>` per row in result order; members carry `Hierarchy`,
//!   `UName`, `Caption`, `LName`, `LNum`, `DisplayInfo`.
//! - `<CellData>` cells numbered row-major (axis 0 fastest) â€” the ordinal
//!   layout Excel's pivot cache is strictest about.
//! - Numeric cells: `<Value xsi:type="xsd:double">` + `<FmtValue>`; NULL
//!   cells: `<FmtValue/>` only (eMondrian's empty-cell shape).
//! - The XSD schema block is emitted verbatim in structure (element order,
//!   `minOccurs`/`maxOccurs`, namespaces) â€” Excel validates against it.

use crate::cellset::{Axis, Cellset, Member};

/// Encode a cellset as MDDataSet XML (inner `<root>` content, without the
/// SOAP envelope â€” the route adds that).
pub fn encode(cs: &Cellset) -> String {
    // The const starts with ">" (closing the root open tag) and ends
    // with "</xsd:schema>" (no trailing newline).
    let mut out = String::with_capacity(1024);
    out.push_str("<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:mddataset\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:EX=\"urn:schemas-microsoft-com:xml-analysis:exception\"");
    out.push_str(XSD_SCHEMA);
    out.push('\n');
    out.push_str("<OlapInfo>\n");
    out.push_str(&encode_olap_info(cs));
    out.push_str("</OlapInfo>\n");
    out.push_str("<Axes>\n");
    for axis in &cs.axes {
        out.push_str(&encode_axis(axis));
    }
    out.push_str("</Axes>\n");
    out.push_str("<CellData>\n");
    out.push_str(&encode_cells(cs));
    out.push_str("</CellData>\n");
    out.push_str("</root>");
    out
}

fn encode_olap_info(cs: &Cellset) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "<CubeInfo>\n<Cube>\n<CubeName>{}</CubeName>\n</Cube>\n</CubeInfo>\n",
        xml_escape(&cs.cube_name)
    ));
    out.push_str("<AxesInfo>\n");
    for axis in cs.axes.iter() {
        out.push_str(&format!("<AxisInfo name=\"{}\">\n", axis.name));
        let hierarchy = axis.hierarchy.trim_start_matches('[').trim_end_matches(']');
        out.push_str(&format!("<HierarchyInfo name=\"{}\">\n", hierarchy));
        out.push_str("<UName name=\"[Measures].[MEMBER_UNIQUE_NAME]\" type=\"xsd:string\"/>\n");
        out.push_str("<Caption name=\"[Measures].[MEMBER_CAPTION]\" type=\"xsd:string\"/>\n");
        out.push_str("<LName name=\"[Measures].[LEVEL_UNIQUE_NAME]\" type=\"xsd:string\"/>\n");
        out.push_str("<LNum name=\"[Measures].[LEVEL_NUMBER]\" type=\"xsd:unsignedInt\"/>\n");
        out.push_str(
            "<DisplayInfo name=\"[Measures].[DISPLAY_INFO]\" type=\"xsd:unsignedInt\"/>\n",
        );
        out.push_str("</HierarchyInfo>\n");
        out.push_str("</AxisInfo>\n");
    }
    out.push_str("<AxisInfo name=\"SlicerAxis\"/>\n");
    out.push_str("</AxesInfo>\n");
    out.push_str("<CellInfo>\n<Value name=\"VALUE\"/>\n<FmtValue name=\"FORMATTED_VALUE\" type=\"xsd:string\"/>\n</CellInfo>\n");
    out
}

fn encode_axis(axis: &Axis) -> String {
    let mut out = String::new();
    out.push_str(&format!("<Axis name=\"{}\">\n", axis.name));
    out.push_str("<Tuples>\n");
    for tuple in &axis.tuples {
        out.push_str("<Tuple>\n");
        for m in tuple {
            out.push_str(&encode_member(m));
        }
        out.push_str("</Tuple>\n");
    }
    out.push_str("</Tuples>\n");
    out.push_str("</Axis>\n");
    out
}

fn encode_member(m: &Member) -> String {
    // eMondrian format: hierarchy without brackets, level name uses Level{N}
    let hierarchy = m.hierarchy.trim_start_matches('[').trim_end_matches(']');
    let level_name = if m.level_name.contains(".[") {
        // Convert [Hierarchy].[Level] to [Hierarchy].Level{N}
        let parts: Vec<&str> = m.level_name.split(".").collect();
        if parts.len() >= 2 {
            let h = parts[0].trim_start_matches('[').trim_end_matches(']');
            let lvl = m.level_number;
            format!("[{h}].Level{lvl}")
        } else {
            m.level_name.clone()
        }
    } else {
        m.level_name.clone()
    };
    format!(
        "<Member Hierarchy=\"{}\">\n<UName>{}</UName>\n<Caption>{}</Caption>\n<LName>{}</LName>\n<LNum>{}</LNum>\n<DisplayInfo>0</DisplayInfo>\n</Member>\n",
        xml_escape_attr(hierarchy),
        xml_escape(&m.unique_name),
        xml_escape(&m.caption),
        xml_escape(&level_name),
        m.level_number,
    )
}

fn encode_cells(cs: &Cellset) -> String {
    let mut out = String::new();
    for (ordinal, row) in cs.cells.iter().enumerate() {
        out.push_str(&format!("<Cell CellOrdinal=\"{ordinal}\">\n"));
        for v in row {
            match v {
                Some(n) => {
                    out.push_str(&format!(
                        "<Value xsi:type=\"xsd:double\">{}</Value>\n",
                        format_f64(*n)
                    ));
                    out.push_str(&format!("<FmtValue>{}</FmtValue>\n", format_f64(*n)));
                }
                // eMondrian's empty-cell shape: FmtValue only, no Value.
                None => out.push_str("<FmtValue/>\n"),
            }
        }
        out.push_str("</Cell>\n");
    }
    out
}

/// Shortest round-trip form (Rust's default `{}` for f64).
fn format_f64(n: f64) -> String {
    format!("{n}")
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_escape_attr(s: &str) -> String {
    xml_escape(s).replace('"', "&quot;")
}

/// The MDDataSet schema block (structure mirrors eMondrian's; Excel
/// validates the response against it).
const XSD_SCHEMA: &str = r#"><xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:schemas-microsoft-com:xml-analysis:mddataset" xmlns="urn:schemas-microsoft-com:xml-analysis:mddataset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" elementFormDefault="qualified">
<xsd:complexType name="MemberType">
<xsd:sequence>
<xsd:element name="UName" type="xsd:string"/>
<xsd:element name="Caption" type="xsd:string"/>
<xsd:element name="LName" type="xsd:string"/>
<xsd:element name="LNum" type="xsd:unsignedInt"/>
<xsd:element name="DisplayInfo" type="xsd:unsignedInt"/>
<xsd:sequence maxOccurs="unbounded" minOccurs="0">
<xsd:any processContents="lax" maxOccurs="unbounded"/>
</xsd:sequence>
</xsd:sequence>
<xsd:attribute name="Hierarchy" type="xsd:string"/>
</xsd:complexType>
<xsd:element name="root">
<xsd:complexType>
<xsd:sequence maxOccurs="unbounded">
<xsd:element name="OlapInfo"/>
<xsd:element name="Axes"/>
<xsd:element name="CellData"/>
</xsd:sequence>
</xsd:complexType>
</xsd:element>
</xsd:schema>"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellset::Member;

    fn member(hierarchy: &str, caption: &str) -> Member {
        Member {
            hierarchy: hierarchy.to_string(),
            unique_name: format!("[{hierarchy}].[{caption}]"),
            caption: caption.to_string(),
            level_name: format!("[{hierarchy}].Level0"),
            level_number: 0,
        }
    }

    fn cellset() -> Cellset {
        Cellset {
            cube_name: "Sales".to_string(),
            axes: vec![
                Axis {
                    name: "Axis0".to_string(),
                    hierarchy: "[Measures]".to_string(),
                    tuples: vec![vec![member("Measures", "Unit Sales")]],
                },
                Axis {
                    name: "Axis1".to_string(),
                    hierarchy: "[Time]".to_string(),
                    tuples: vec![vec![member("Time", "Q1")], vec![member("Time", "Q2")]],
                },
            ],
            cells: vec![vec![Some(16.0)], vec![None]],
        }
    }

    #[test]
    fn encodes_e_mondrian_shape() {
        let xml = encode(&cellset());
        assert!(
            xml.contains("<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:mddataset\""),
            "{xml}"
        );
        assert!(xml.contains("<AxisInfo name=\"Axis0\">"), "{xml}");
        assert!(xml.contains("<AxisInfo name=\"SlicerAxis\"/>"), "{xml}");
        assert!(
            xml.contains("<UName>[Measures].[Unit Sales]</UName>"),
            "{xml}"
        );
        assert!(xml.contains("<Caption>Unit Sales</Caption>"), "{xml}");
        assert!(xml.contains("<LName>[Measures].Level0</LName>"), "{xml}");
        assert!(xml.contains("<LNum>0</LNum>"), "{xml}");
        assert!(xml.contains("<DisplayInfo>0</DisplayInfo>"), "{xml}");
    }

    #[test]
    fn cell_ordinals_are_row_major() {
        let xml = encode(&cellset());
        assert!(xml.contains("<Cell CellOrdinal=\"0\">"), "{xml}");
        assert!(xml.contains("<Cell CellOrdinal=\"1\">"), "{xml}");
        // First cell has Value + FmtValue; second is NULL â†’ FmtValue only.
        let cell0 = xml.find("<Cell CellOrdinal=\"0\">").unwrap();
        let cell1 = xml.find("<Cell CellOrdinal=\"1\">").unwrap();
        let block0 = &xml[cell0..cell1];
        assert!(
            block0.contains("<Value xsi:type=\"xsd:double\">16</Value>"),
            "{block0}"
        );
        assert!(block0.contains("<FmtValue>16</FmtValue>"), "{block0}");
        let block1 = &xml[cell1..];
        assert!(!block1.contains("<Value"), "{block1}");
        assert!(block1.contains("<FmtValue/>"), "{block1}");
    }

    #[test]
    fn empty_member_encodes_empty_tags() {
        let cs = Cellset {
            cube_name: "Sales".to_string(),
            axes: vec![Axis {
                name: "Axis0".to_string(),
                hierarchy: "[Time]".to_string(),
                tuples: vec![vec![Member::empty("[Time]")]],
            }],
            cells: vec![vec![Some(1.0)]],
        };
        let xml = encode(&cs);
        assert!(xml.contains("<UName></UName>"), "{xml}");
        assert!(xml.contains("<Caption></Caption>"), "{xml}");
    }

    #[test]
    fn output_is_well_formed_xml() {
        let xml = encode(&cellset());
        // Self-check: parse back with quick-xml (event-level well-formedness).
        use quick_xml::events::Event;
        use quick_xml::Reader;
        let mut reader = Reader::from_str(&xml);
        reader.config_mut().trim_text(true);
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(e) => panic!("malformed XML at {:?}: {e}", reader.buffer_position()),
            }
            buf.clear();
        }
    }

    #[test]
    fn special_chars_are_escaped() {
        let mut cs = cellset();
        cs.axes[0].tuples[0][0].caption = "A & B <x>".to_string();
        let xml = encode(&cs);
        assert!(
            xml.contains("<Caption>A &amp; B &lt;x&gt;</Caption>"),
            "{xml}"
        );
    }
}
