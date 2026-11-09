//! MDDataSet XML encoder (Phase 3 Step 3.4).
//!
//! Cellset → strict XMLA `MDDataSet` XML (axes, slicer, cell data with
//! `FmtValue`/`Value` typing), byte-shape compatible where Excel is picky.
//! Golden-tested against the eMondrian oracle in
//! `crates/rolap-test-harness/tests/xmla_compat.rs`. See `PLAN.md` Step 3.4
//! and `SPEC.md` §1.4.
//!
//! Layout mirrors eMondrian's `TupleFormat` Execute response:
//! - `<Axes>` in axis order (Axis0, Axis1, …), each `<Tuples>` with one
//!   `<Tuple>` per row in result order. Each tuple holds **one member per
//!   hierarchy** (not one per level column) carrying the full member path.
//! - `<CellData>` cells numbered row-major (axis 0 fastest) — the ordinal
//!   layout Excel's pivot cache is strictest about.
//! - Numeric cells: `<Value xsi:type="xsd:double">` + `<FmtValue>`; NULL
//!   cells: `<FmtValue/>` only (eMondrian's empty-cell shape).
//! - The document is pretty-printed with a two-space step, because the
//!   corpus compares normalized bytes against the oracle. See
//!   `docs/PHASE3-T4-MDXDATASET-PARITY.md`.

use crate::cellset::{Axis, Cellset, Member};

/// Two spaces per nesting level, and `<root>` sits two levels in (four
/// columns) because the route wraps it in `<ExecuteResponse><return>`.
const STEP: usize = 2;
const ROOT_DEPTH: usize = 2;

/// A tiny depth-tracking writer. XMLA responses are byte-compared against
/// eMondrian's pretty-printed output, so indentation is part of the contract
/// and hand-built string concatenation kept drifting.
struct Xml {
    buf: String,
    depth: usize,
}

impl Xml {
    fn new(depth: usize) -> Self {
        Self {
            buf: String::with_capacity(2048),
            depth,
        }
    }

    fn line(&mut self, text: &str) {
        for _ in 0..self.depth {
            for _ in 0..STEP {
                self.buf.push(' ');
            }
        }
        self.buf.push_str(text);
        self.buf.push('\n');
    }

    fn open(&mut self, text: &str) {
        self.line(text);
        self.depth += 1;
    }

    fn close(&mut self, text: &str) {
        self.depth = self.depth.saturating_sub(1);
        self.line(text);
    }

    /// Write a block that carries its own relative indentation (the XSD
    /// schema), shifting every line to the current depth.
    fn indented_block(&mut self, block: &str) {
        let pad = " ".repeat(self.depth * STEP);
        for line in block.lines() {
            self.buf.push_str(&pad);
            self.buf.push_str(line);
            self.buf.push('\n');
        }
    }
}

/// Encode a cellset as MDDataSet XML (inner `<root>` content, without the
/// SOAP envelope — the route adds that).
pub fn encode(cs: &Cellset) -> String {
    let mut x = Xml::new(ROOT_DEPTH);
    x.open(
        "<root xmlns=\"urn:schemas-microsoft-com:xml-analysis:mddataset\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
         xmlns:EX=\"urn:schemas-microsoft-com:xml-analysis:exception\">",
    );
    x.indented_block(XSD_SCHEMA);
    encode_olap_info(&mut x, cs);
    encode_axes(&mut x, cs);
    encode_cells(&mut x, cs);
    x.close("</root>");
    x.buf
}

fn encode_olap_info(x: &mut Xml, cs: &Cellset) {
    x.open("<OlapInfo>");
    x.open("<CubeInfo>");
    x.open("<Cube>");
    x.line(&format!(
        "<CubeName>{}</CubeName>",
        xml_escape(&cs.cube_name)
    ));
    // eMondrian stamps the cube's last data/schema update here (in the
    // Analysis Services engine namespace). Excel only uses them as cache
    // hints; the harness redacts the values, which change per server start.
    for tag in ["LastDataUpdate", "LastSchemaUpdate"] {
        x.line(&format!(
            "<{tag} xmlns=\"http://schemas.microsoft.com/analysisservices/2003/engine\">\
             1970-01-01T00:00:00</{tag}>"
        ));
    }
    x.close("</Cube>");
    x.close("</CubeInfo>");

    x.open("<AxesInfo>");
    for axis in &cs.axes {
        x.open(&format!("<AxisInfo name=\"{}\">", axis.name));
        encode_axis_info(x, axis);
        x.close("</AxisInfo>");
    }
    // The slicer axis is declared only as an empty `AxisInfo` when there is
    // no `WHERE`, and carries its hierarchy when there is one (eMondrian's
    // shape: a slicer member the answer never declares is invisible).
    match &cs.slicer {
        Some(slicer) => {
            x.open(&format!("<AxisInfo name=\"{}\">", slicer.name));
            encode_axis_info(x, slicer);
            x.close("</AxisInfo>");
        }
        // Excel always expects the slicer axis declared, even when empty.
        None => x.line("<AxisInfo name=\"SlicerAxis\"/>"),
    }
    x.close("</AxesInfo>");

    x.open("<CellInfo>");
    // The declared property list is the one the client asked for, in the order
    // it asked (a cell property list is read positionally, like a rowset
    // schema — see `docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md`). With no
    // `CELL PROPERTIES` clause Mondrian answers `VALUE` + `FORMATTED_VALUE`,
    // which is what the corpus golden files were captured against.
    for property in requested_cell_properties(cs) {
        let (element, name, ty) = property.declaration();
        if ty.is_empty() {
            x.line(&format!("<{element} name=\"{name}\"/>"));
        } else {
            x.line(&format!("<{element} name=\"{name}\" type=\"{ty}\"/>"));
        }
    }
    x.close("</CellInfo>");
    x.close("</OlapInfo>");
}

/// A cell property Excel can ask for, and what eMondrian does with it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CellProperty {
    Value,
    FormattedValue,
    FormatString,
    Language,
    BackColor,
    ForeColor,
    FontFlags,
}

impl CellProperty {
    fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_uppercase().as_str() {
            "VALUE" => Some(Self::Value),
            "FORMATTED_VALUE" => Some(Self::FormattedValue),
            "FORMAT_STRING" => Some(Self::FormatString),
            "LANGUAGE" => Some(Self::Language),
            "BACK_COLOR" => Some(Self::BackColor),
            "FORE_COLOR" => Some(Self::ForeColor),
            "FONT_FLAGS" => Some(Self::FontFlags),
            _ => None,
        }
    }

    /// `CellInfo` declaration: (element, property name, `xsd:` type). The
    /// property name is the OLE DB name, never the element name — eMondrian
    /// declares `<FormatString name="FORMAT_STRING" type="xsd:string"/>`.
    fn declaration(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Value => ("Value", "VALUE", ""),
            Self::FormattedValue => ("FmtValue", "FORMATTED_VALUE", "xsd:string"),
            Self::FormatString => ("FormatString", "FORMAT_STRING", "xsd:string"),
            Self::Language => ("Language", "LANGUAGE", "xsd:unsignedInt"),
            Self::BackColor => ("BackColor", "BACK_COLOR", "xsd:unsignedInt"),
            Self::ForeColor => ("ForeColor", "FORE_COLOR", "xsd:unsignedInt"),
            Self::FontFlags => ("FontFlags", "FONT_FLAGS", "xsd:int"),
        }
    }
}

/// The properties to declare: the client's list, deduplicated, or Mondrian's
/// default when it sent none.
fn requested_cell_properties(cs: &Cellset) -> Vec<CellProperty> {
    let mut out: Vec<CellProperty> = Vec::new();
    for name in &cs.cell_properties {
        if let Some(p) = CellProperty::parse(name) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    if out.is_empty() {
        out.push(CellProperty::Value);
        out.push(CellProperty::FormattedValue);
    }
    out
}

/// Property names are hierarchy-qualified, as eMondrian emits them
/// (`[Time].[MEMBER_UNIQUE_NAME]`, never a hardwired `[Measures]`).
///
/// One `<HierarchyInfo>` per hierarchy the axis spans — a crossjoin axis
/// declares every one of its hierarchies, in tuple order.
fn encode_axis_info(x: &mut Xml, axis: &Axis) {
    let with_parent = requests_parent(axis);
    for hierarchy in &axis.hierarchies {
        encode_hierarchy_info(x, hierarchy, with_parent);
    }
}

fn encode_hierarchy_info(x: &mut Xml, hierarchy: &str, with_parent: bool) {
    let hier = bracketed(hierarchy);
    x.open(&format!(
        "<HierarchyInfo name=\"{}\">",
        xml_escape_attr(&hier)
    ));
    for (element, prop, ty) in [
        ("UName", "MEMBER_UNIQUE_NAME", "xsd:string"),
        ("Caption", "MEMBER_CAPTION", "xsd:string"),
        ("LName", "LEVEL_UNIQUE_NAME", "xsd:string"),
        ("LNum", "LEVEL_NUMBER", "xsd:unsignedInt"),
        ("DisplayInfo", "DISPLAY_INFO", "xsd:unsignedInt"),
    ] {
        x.line(&format!(
            "<{element} name=\"{hier}.[{prop}]\" type=\"{ty}\"/>"
        ));
    }
    // Declared after `DisplayInfo`, as eMondrian does: the client reads this
    // list positionally, so a property emitted in the wrong slot is the
    // member-property equivalent of the `MDSCHEMA_LEVELS` column-order bug.
    if with_parent {
        x.line(&format!(
            "<PARENT_UNIQUE_NAME name=\"{hier}.[PARENT_UNIQUE_NAME]\" type=\"xsd:string\"/>"
        ));
    }
    x.close("</HierarchyInfo>");
}

fn encode_axes(x: &mut Xml, cs: &Cellset) {
    x.open("<Axes>");
    let mut axes: Vec<&Axis> = cs.axes.iter().collect();
    if let Some(slicer) = &cs.slicer {
        axes.push(slicer);
    }
    for axis in axes {
        let with_parent = requests_parent(axis);
        x.open(&format!("<Axis name=\"{}\">", axis.name));
        x.open("<Tuples>");
        for tuple in &axis.tuples {
            x.open("<Tuple>");
            for m in tuple {
                encode_member(x, m, with_parent);
            }
            x.close("</Tuple>");
        }
        x.close("</Tuples>");
        x.close("</Axis>");
    }
    x.close("</Axes>");
}

/// Did the client ask for `PARENT_UNIQUE_NAME` on this axis?
///
/// Excel asks on every axis it refreshes. The property must then appear both in
/// `HierarchyInfo` (declaring it) and on each member (carrying the value), or
/// the client has no parent link for the member it just read.
fn requests_parent(axis: &Axis) -> bool {
    axis.properties
        .iter()
        .any(|p| p.eq_ignore_ascii_case("PARENT_UNIQUE_NAME"))
}

/// eMondrian's member: `Hierarchy` keeps its brackets, `LName` is already
/// `[Hierarchy].[Level Name]`, and `DisplayInfo` is carried as computed.
///
/// The `Hierarchy` attribute is bracketed here rather than trusted from the
/// `Member`: a tuple member binds to `<HierarchyInfo name="…">` **by this
/// attribute**, and `HierarchyInfo` is bracketed by the encoder. A member
/// whose name arrived bare (`Time`) then reads as a member of no hierarchy,
/// which MSOLAP reports as a null in a non-nullable column.
fn encode_member(x: &mut Xml, m: &Member, with_parent: bool) {
    x.open(&format!(
        "<Member Hierarchy=\"{}\">",
        xml_escape_attr(&bracketed(&m.hierarchy))
    ));
    x.line(&format!("<UName>{}</UName>", xml_escape(&m.unique_name)));
    x.line(&format!("<Caption>{}</Caption>", xml_escape(&m.caption)));
    x.line(&format!("<LName>{}</LName>", xml_escape(&m.level_name)));
    x.line(&format!("<LNum>{}</LNum>", m.level_number));
    x.line(&format!("<DisplayInfo>{}</DisplayInfo>", m.display_info));
    if with_parent {
        if let Some(parent) = &m.parent_unique_name {
            x.line(&format!(
                "<PARENT_UNIQUE_NAME>{}</PARENT_UNIQUE_NAME>",
                xml_escape(parent)
            ));
        }
    }
    x.close("</Member>");
}

fn encode_cells(x: &mut Xml, cs: &Cellset) {
    let properties = requested_cell_properties(cs);
    x.open("<CellData>");
    // `cs.cells` is already the dense ordinal space with axis 0 varying
    // fastest (see `cellset::build_cells`); the ordinal is the index, and the
    // cell names the measure whose format applies. One `<Cell>` per ordinal,
    // never one `<Cell>` carrying several measures: the client reads cells by
    // ordinal.
    for (ordinal, cell) in cs.cells.iter().enumerate() {
        x.open(&format!("<Cell CellOrdinal=\"{ordinal}\">"));
        let v = &cell.value;
        let fmt = cs
            .measure_formats
            .get(cell.measure)
            .and_then(|f| f.as_deref())
            .unwrap_or(DEFAULT_FORMAT_STRING);
        for property in &properties {
                match property {
                    CellProperty::Value => {
                        // Empty cell: no `<Value>`, exactly as eMondrian.
                        if let Some(n) = v {
                            x.line(&format!(
                                "<Value xsi:type=\"xsd:double\">{}</Value>",
                                format_f64(*n)
                            ));
                        }
                    }
                    // `FormatString` carries the measure's number format
                    // itself, not the formatted value — that is why eMondrian
                    // emits `#,###` here and nothing for an empty cell.
                    CellProperty::FormatString => {
                        if v.is_some() {
                            x.line(&format!("<FormatString>{}</FormatString>", xml_escape(fmt)));
                        }
                    }
                    CellProperty::FormattedValue => match v {
                        Some(n) => x.line(&format!(
                            "<FmtValue>{}</FmtValue>",
                            xml_escape(&format_measure(*n, fmt))
                        )),
                        // eMondrian's empty-cell shape: FmtValue only, no Value.
                        None => x.line("<FmtValue/>"),
                    },
                    // Declared but never materialized by the oracle: the
                    // client reads its own default for these.
                    CellProperty::Language | CellProperty::BackColor
                    | CellProperty::ForeColor => {}
                    CellProperty::FontFlags => x.line("<FontFlags>0</FontFlags>"),
                }
            }
            x.close("</Cell>");
    }
    x.close("</CellData>");
}

/// Mondrian's format for a measure that declares none (a query-time
/// calculated member whose expression references no formatted measure).
/// Its `ClassicalCellFormatter` falls back to two decimals, and the compat
/// oracle renders `334.8399999999999` as `334.84`.
const DEFAULT_FORMAT_STRING: &str = "#,###.00";

/// Shortest round-trip form (Rust's default `{}` for f64): `16`, not `16.0`.
fn format_f64(n: f64) -> String {
    format!("{n}")
}

/// Apply an Excel-style number format to a cell value for `FORMATTED_VALUE`.
///
/// The supported subset is what measure `formatString`s actually use:
/// grouping (`#`,`0` before the decimal point mean the same thing here), a
/// fixed number of decimal places taken from the digits after `.`, and an
/// optional trailing `%`. Anything else (currency prefixes, conditional
/// sections) is not silently reinterpreted — the digits are still formatted
/// and the literal affixes are dropped, which is the same degradation eMondrian
/// applies when it cannot parse a format.
fn format_measure(value: f64, format: &str) -> String {
    let (body, suffix) = match format.strip_suffix('%') {
        Some(rest) => (rest, "%"),
        None => (format, ""),
    };
    let scaled = if suffix.is_empty() {
        value
    } else {
        value * 100.0
    };
    let (int_pattern, frac_pattern) = match body.split_once('.') {
        Some((i, f)) => (i, f),
        None => (body, ""),
    };
    let grouping = int_pattern.contains(',');
    let decimals = frac_pattern
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '#')
        .count();
    let negative = scaled.is_sign_negative() && scaled != 0.0;
    let rendered = format!("{:.*}", decimals, scaled.abs());
    let (int_digits, frac_digits) = match rendered.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (rendered.clone(), None),
    };
    let grouped = if grouping {
        group_thousands(&int_digits)
    } else {
        int_digits
    };
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(&grouped);
    if let Some(f) = frac_digits {
        if !f.is_empty() {
            out.push('.');
            out.push_str(&f);
        }
    }
    out.push_str(suffix);
    out
}

/// `1234567` → `1,234,567`.
fn group_thousands(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `[Hierarchy]`, from either `[Hierarchy]` or a bare `Hierarchy`.
fn bracketed(name: &str) -> String {
    let name = name.trim();
    if name.starts_with('[') && name.ends_with(']') {
        name.to_string()
    } else {
        format!("[{name}]")
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_escape_attr(s: &str) -> String {
    xml_escape(s).replace('"', "&quot;")
}

/// The MDDataSet schema, with indentation **relative** to the
/// `<xsd:schema>` line (2 spaces per level). [`encode`] shifts the whole
/// block to the current depth. Structure is eMondrian's verbatim; Excel
/// validates responses against it.
const XSD_SCHEMA: &str = r#"<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:schemas-microsoft-com:xml-analysis:mddataset" xmlns="urn:schemas-microsoft-com:xml-analysis:mddataset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql" elementFormDefault="qualified">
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
  <xsd:complexType name="PropType">
    <xsd:attribute name="name" type="xsd:string"/>
  </xsd:complexType>
  <xsd:complexType name="TupleType">
    <xsd:sequence maxOccurs="unbounded">
      <xsd:element name="Member" type="MemberType"/>
    </xsd:sequence>
  </xsd:complexType>
  <xsd:complexType name="MembersType">
    <xsd:sequence maxOccurs="unbounded">
      <xsd:element name="Member" type="MemberType"/>
    </xsd:sequence>
    <xsd:attribute name="Hierarchy" type="xsd:string"/>
  </xsd:complexType>
  <xsd:complexType name="TuplesType">
    <xsd:sequence maxOccurs="unbounded">
      <xsd:element name="Tuple" type="TupleType"/>
    </xsd:sequence>
  </xsd:complexType>
  <xsd:complexType name="CrossProductType">
    <xsd:sequence>
      <xsd:choice minOccurs="0" maxOccurs="unbounded">
        <xsd:element name="Members" type="MembersType"/>
        <xsd:element name="Tuples" type="TuplesType"/>
      </xsd:choice>
    </xsd:sequence>
    <xsd:attribute name="Size" type="xsd:unsignedInt"/>
  </xsd:complexType>
  <xsd:complexType name="OlapInfo">
    <xsd:sequence>
      <xsd:element name="CubeInfo">
        <xsd:complexType>
          <xsd:sequence>
            <xsd:element name="Cube" maxOccurs="unbounded">
              <xsd:complexType>
                <xsd:sequence>
                  <xsd:element name="CubeName" type="xsd:string"/>
                </xsd:sequence>
              </xsd:complexType>
            </xsd:element>
          </xsd:sequence>
        </xsd:complexType>
      </xsd:element>
      <xsd:element name="AxesInfo">
        <xsd:complexType>
          <xsd:sequence>
            <xsd:element name="AxisInfo" maxOccurs="unbounded">
              <xsd:complexType>
                <xsd:sequence>
                  <xsd:element name="HierarchyInfo" minOccurs="0" maxOccurs="unbounded">
                    <xsd:complexType>
                      <xsd:sequence>
                        <xsd:sequence maxOccurs="unbounded">
                          <xsd:element name="UName" type="PropType"/>
                          <xsd:element name="Caption" type="PropType"/>
                          <xsd:element name="LName" type="PropType"/>
                          <xsd:element name="LNum" type="PropType"/>
                          <xsd:element name="DisplayInfo" type="PropType" minOccurs="0" maxOccurs="unbounded"/>
                        </xsd:sequence>
                        <xsd:sequence>
                          <xsd:any processContents="lax" minOccurs="0" maxOccurs="unbounded"/>
                        </xsd:sequence>
                      </xsd:sequence>
                      <xsd:attribute name="name" type="xsd:string" use="required"/>
                    </xsd:complexType>
                  </xsd:element>
                </xsd:sequence>
                <xsd:attribute name="name" type="xsd:string"/>
              </xsd:complexType>
            </xsd:element>
          </xsd:sequence>
        </xsd:complexType>
      </xsd:element>
      <xsd:element name="CellInfo">
        <xsd:complexType>
          <xsd:sequence>
            <xsd:sequence minOccurs="0" maxOccurs="unbounded">
              <xsd:choice>
                <xsd:element name="Value" type="PropType"/>
                <xsd:element name="FmtValue" type="PropType"/>
                <xsd:element name="BackColor" type="PropType"/>
                <xsd:element name="ForeColor" type="PropType"/>
                <xsd:element name="FontName" type="PropType"/>
                <xsd:element name="FontSize" type="PropType"/>
                <xsd:element name="FontFlags" type="PropType"/>
                <xsd:element name="FormatString" type="PropType"/>
                <xsd:element name="NonEmptyBehavior" type="PropType"/>
                <xsd:element name="SolveOrder" type="PropType"/>
                <xsd:element name="Updateable" type="PropType"/>
                <xsd:element name="Visible" type="PropType"/>
                <xsd:element name="Expression" type="PropType"/>
              </xsd:choice>
            </xsd:sequence>
            <xsd:sequence maxOccurs="unbounded" minOccurs="0">
              <xsd:any processContents="lax" maxOccurs="unbounded"/>
            </xsd:sequence>
          </xsd:sequence>
        </xsd:complexType>
      </xsd:element>
    </xsd:sequence>
  </xsd:complexType>
  <xsd:complexType name="Axes">
    <xsd:sequence maxOccurs="unbounded">
      <xsd:element name="Axis">
        <xsd:complexType>
          <xsd:choice minOccurs="0" maxOccurs="unbounded">
            <xsd:element name="CrossProduct" type="CrossProductType"/>
            <xsd:element name="Tuples" type="TuplesType"/>
            <xsd:element name="Members" type="MembersType"/>
          </xsd:choice>
          <xsd:attribute name="name" type="xsd:string"/>
        </xsd:complexType>
      </xsd:element>
    </xsd:sequence>
  </xsd:complexType>
  <xsd:complexType name="CellData">
    <xsd:sequence>
      <xsd:element name="Cell" minOccurs="0" maxOccurs="unbounded">
        <xsd:complexType>
          <xsd:sequence maxOccurs="unbounded">
            <xsd:choice>
              <xsd:element name="Value"/>
              <xsd:element name="FmtValue" type="xsd:string"/>
              <xsd:element name="BackColor" type="xsd:unsignedInt"/>
              <xsd:element name="ForeColor" type="xsd:unsignedInt"/>
              <xsd:element name="FontName" type="xsd:string"/>
              <xsd:element name="FontSize" type="xsd:unsignedShort"/>
              <xsd:element name="FontFlags" type="xsd:unsignedInt"/>
              <xsd:element name="FormatString" type="xsd:string"/>
              <xsd:element name="NonEmptyBehavior" type="xsd:unsignedShort"/>
              <xsd:element name="SolveOrder" type="xsd:unsignedInt"/>
              <xsd:element name="Updateable" type="xsd:unsignedInt"/>
              <xsd:element name="Visible" type="xsd:unsignedInt"/>
              <xsd:element name="Expression" type="xsd:string"/>
            </xsd:choice>
          </xsd:sequence>
          <xsd:attribute name="CellOrdinal" type="xsd:unsignedInt" use="required"/>
        </xsd:complexType>
      </xsd:element>
    </xsd:sequence>
  </xsd:complexType>
  <xsd:element name="root">
    <xsd:complexType>
      <xsd:sequence maxOccurs="unbounded">
        <xsd:element name="OlapInfo" type="OlapInfo"/>
        <xsd:element name="Axes" type="Axes"/>
        <xsd:element name="CellData" type="CellData"/>
      </xsd:sequence>
    </xsd:complexType>
  </xsd:element>
</xsd:schema>"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn member(hierarchy: &str, caption: &str) -> Member {
        Member {
            hierarchy: format!("[{hierarchy}]"),
            unique_name: format!("[{hierarchy}].[{caption}]"),
            caption: caption.to_string(),
            level_name: format!("[{hierarchy}].[MeasuresLevel]"),
            level_number: 0,
            display_info: 0,
            parent_unique_name: None,
        }
    }

    fn cellset() -> Cellset {
        Cellset {
            cube_name: "Sales".to_string(),
            axes: vec![
                Axis {
                    name: "Axis0".to_string(),
                    hierarchies: vec!["[Measures]".to_string()],
                    tuples: vec![vec![member("Measures", "Unit Sales")]],
                    properties: vec![],
                },
                Axis {
                    name: "Axis1".to_string(),
                    hierarchies: vec!["[Time]".to_string()],
                    tuples: vec![vec![member("Time", "Q1")], vec![member("Time", "Q2")]],
                    properties: vec![],
                },
            ],
            cells: vec![cell(Some(16.0)), cell(None)],
            slicer: None,
            measure_formats: vec![Some("#,###".to_string())],
            cell_properties: Vec::new(),
        }
    }

    fn cell(value: Option<f64>) -> crate::cellset::Cell {
        crate::cellset::Cell { value, measure: 0 }
    }

    fn cell_m(value: Option<f64>, measure: usize) -> crate::cellset::Cell {
        crate::cellset::Cell { value, measure }
    }

    #[test]
    fn member_shape_matches_the_e_mondrian_golden() {
        // The eMondrian golden for "unit sales by quarter" is:
        //   <Member Hierarchy="[Time]">
        //     <UName>[Time].[1997].[Q1]</UName>
        //     <Caption>Q1</Caption>
        //     <LName>[Time].[Quarter]</LName>
        //     <LNum>2</LNum>
        // Bracketed hierarchy attr, real level name, full path, LNum = depth.
        let cs = Cellset {
            cube_name: "Sales".to_string(),
            axes: vec![
                Axis {
                    name: "Axis0".to_string(),
                    hierarchies: vec!["[Measures]".to_string()],
                    tuples: vec![vec![Member {
                        hierarchy: "[Measures]".to_string(),
                        unique_name: "[Measures].[Unit Sales]".to_string(),
                        caption: "Unit Sales".to_string(),
                        level_name: "[Measures].[MeasuresLevel]".to_string(),
                        level_number: 0,
                        display_info: 0,
                        parent_unique_name: None,
                    }]],
                    properties: vec![],
                },
                Axis {
                    name: "Axis1".to_string(),
                    hierarchies: vec!["[Time]".to_string()],
                    tuples: vec![vec![Member {
                        hierarchy: "[Time]".to_string(),
                        unique_name: "[Time].[1997].[Q1]".to_string(),
                        caption: "Q1".to_string(),
                        level_name: "[Time].[Quarter]".to_string(),
                        level_number: 2,
                        display_info: 3,
                        parent_unique_name: None,
                    }]],
                    properties: vec![],
                },
            ],
            cells: vec![cell(Some(16.0))],
            slicer: None,
            measure_formats: vec![Some("#,###".to_string())],
            cell_properties: Vec::new(),
        };
        let xml = encode(&cs);
        assert!(
            xml.contains("\n              <Member Hierarchy=\"[Time]\">\n"),
            "member sits at depth 7 (14 columns): {xml}"
        );
        assert!(xml.contains("<UName>[Time].[1997].[Q1]</UName>"), "{xml}");
        assert!(xml.contains("<LName>[Time].[Quarter]</LName>"), "{xml}");
        assert!(xml.contains("<LNum>2</LNum>"), "{xml}");
        assert!(xml.contains("<DisplayInfo>3</DisplayInfo>"), "{xml}");
        // Property names are hierarchy-qualified, not hardwired to Measures.
        assert!(
            xml.contains("<UName name=\"[Time].[MEMBER_UNIQUE_NAME]\" type=\"xsd:string\"/>"),
            "{xml}"
        );
    }

    #[test]
    fn blocks_land_at_the_e_mondrian_columns() {
        let xml = encode(&cellset());
        // Reference indentation: <root> 4, its children 6, then 8, 10, 12…
        assert!(xml.starts_with("    <root "), "{xml}");
        assert!(xml.contains("\n      <xsd:schema "), "{xml}");
        assert!(xml.contains("\n        <xsd:complexType name="), "{xml}");
        assert!(xml.contains("\n          <xsd:sequence>\n"), "{xml}");
        assert!(xml.contains("\n      <OlapInfo>\n"), "{xml}");
        assert!(xml.contains("\n        <CubeInfo>\n"), "{xml}");
        assert!(xml.contains("\n          <Cube>\n"), "{xml}");
        assert!(xml.contains("\n      <Axes>\n"), "{xml}");
        assert!(xml.contains("\n        <Axis name=\"Axis0\">\n"), "{xml}");
        assert!(xml.contains("\n          <Tuples>\n"), "{xml}");
        assert!(xml.contains("\n            <Tuple>\n"), "{xml}");
        assert!(xml.contains("\n      <CellData>\n"), "{xml}");
        assert!(
            xml.contains("\n        <Cell CellOrdinal=\"0\">\n"),
            "{xml}"
        );
        assert!(xml.ends_with("    </root>\n"), "{xml}");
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
        assert!(
            xml.contains("<LName>[Measures].[MeasuresLevel]</LName>"),
            "{xml}"
        );
        assert!(xml.contains("<LNum>0</LNum>"), "{xml}");
        assert!(xml.contains("<DisplayInfo>0</DisplayInfo>"), "{xml}");
        // CubeInfo carries the namespaced update stamps eMondrian emits.
        assert!(
            xml.contains(
                "<LastDataUpdate xmlns=\"http://schemas.microsoft.com/analysisservices/2003/engine\">"
            ),
            "{xml}"
        );
        assert!(xml.contains("<LastSchemaUpdate xmlns="), "{xml}");
    }

    #[test]
    fn a_crossjoin_axis_declares_one_hierarchy_info_per_hierarchy() {
        // `CrossJoin({[Product].[Product Family].Members}, {[Time].[1997]})`
        // is ONE axis spanning TWO hierarchies. eMondrian declares both
        // `<HierarchyInfo>` blocks on that axis, in tuple order; emitting one
        // per axis made the Product columns show up as
        // `[foodmart.product.product_family]` in Excel's field list.
        let cs = Cellset {
            cube_name: "Sales".to_string(),
            axes: vec![Axis {
                name: "Axis1".to_string(),
                hierarchies: vec!["Product".to_string(), "Time".to_string()],
                tuples: vec![vec![member("Product", "Drink"), member("Time", "1997")]],
                properties: vec![],
            }],
            cells: vec![cell(Some(1.0))],
            slicer: None,
            measure_formats: vec![None],
            cell_properties: Vec::new(),
        };
        let xml = encode(&cs);
        let product = xml
            .find("<HierarchyInfo name=\"[Product]\">")
            .expect("product");
        let time = xml.find("<HierarchyInfo name=\"[Time]\">").expect("time");
        assert!(product < time, "hierarchies must keep tuple order:\n{xml}");
        assert!(
            xml.contains("<UName name=\"[Product].[MEMBER_UNIQUE_NAME]\""),
            "{xml}"
        );
        assert!(
            xml.contains("<UName name=\"[Time].[MEMBER_UNIQUE_NAME]\""),
            "{xml}"
        );
        // Exactly the two declared hierarchies, no duplicates.
        assert_eq!(xml.matches("<HierarchyInfo name=").count(), 2, "{xml}");
    }

    #[test]
    fn cell_ordinals_are_row_major() {
        let xml = encode(&cellset());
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
                hierarchies: vec!["[Time]".to_string()],
                tuples: vec![vec![Member::empty("[Time]")]],
                properties: vec![],
            }],
            cells: vec![cell(Some(1.0))],
            slicer: None,
            measure_formats: vec![None],
            cell_properties: Vec::new(),
        };
        let xml = encode(&cs);
        assert!(xml.contains("<UName></UName>"), "{xml}");
        assert!(xml.contains("<Caption></Caption>"), "{xml}");
    }

    #[test]
    fn output_is_well_formed_xml() {
        let xml = encode(&cellset());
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
    fn formatted_values_follow_the_measure_format_string() {
        // eMondrian's FoodMart Store Sales is `#,###.00`: 1086.84 →
        // `1,086.84`, 752 → `752.00`. Unit Sales is `#,###`: 1499.97 →
        // `1,500`. A measure with no declared format falls back to Mondrian's
        // two-decimal default, which is why `Profit` (calculated) renders
        // `334.84` rather than `334.8399999999999`.
        assert_eq!(format_measure(1086.84, "#,###.00"), "1,086.84");
        assert_eq!(format_measure(752.0, "#,###.00"), "752.00");
        assert_eq!(format_measure(334.8399999999999, "#,###.00"), "334.84");
        assert_eq!(format_measure(1499.97, "#,###"), "1,500");
        assert_eq!(format_measure(16.0, "#,###"), "16");
        assert_eq!(format_measure(34.9, "#,###.00"), "34.90");
        assert_eq!(format_measure(0.0, "#,###"), "0");
        assert_eq!(format_measure(-1234.5, "#,###.00"), "-1,234.50");
        assert_eq!(format_measure(1234567.0, "#,###"), "1,234,567");
        assert_eq!(format_measure(0.125, "0.0%"), "12.5%");
        // No grouping, no decimals: plain integer text.
        assert_eq!(format_measure(42.0, "0"), "42");
    }

    #[test]
    fn one_cell_per_measure_value_in_row_major_order() {
        // Three measures on COLUMNS and one row are ordinals 0, 1, 2 — three
        // `<Cell>` elements. Emitting one `<Cell>` with three `<Value>`
        // children would put three values in one cell, which no client reads.
        let cs = Cellset {
            cube_name: "Sales".to_string(),
            axes: vec![Axis {
                name: "Axis0".to_string(),
                hierarchies: vec!["[Measures]".to_string()],
                tuples: vec![
                    vec![member("Measures", "Store Sales")],
                    vec![member("Measures", "Store Cost")],
                    vec![member("Measures", "Profit")],
                ],
                properties: vec![],
            }],
            cells: vec![
                cell_m(Some(1086.84), 0),
                cell_m(Some(752.0), 1),
                cell_m(Some(334.84), 2),
            ],
            slicer: None,
            measure_formats: vec![
                Some("#,###.00".to_string()),
                Some("#,###.00".to_string()),
                None,
            ],
            cell_properties: Vec::new(),
        };
        let xml = encode(&cs);
        assert_eq!(xml.matches("<Cell CellOrdinal=").count(), 3, "{xml}");
        for (ordinal, expected) in [
            (0, "<Cell CellOrdinal=\"0\">"),
            (1, "<Cell CellOrdinal=\"1\">"),
            (2, "<Cell CellOrdinal=\"2\">"),
        ] {
            assert!(xml.contains(expected), "missing ordinal {ordinal}: {xml}");
        }
        assert!(xml.contains("<FmtValue>1,086.84</FmtValue>"), "{xml}");
        assert!(xml.contains("<FmtValue>752.00</FmtValue>"), "{xml}");
        assert!(xml.contains("<FmtValue>334.84</FmtValue>"), "{xml}");
        assert_eq!(xml.matches("<Value xsi:type").count(), 3, "{xml}");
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

    #[test]
    fn parent_unique_name_is_declared_last_and_emitted_per_member() {
        // Excel's pivot refresh sends `DIMENSION PROPERTIES PARENT_UNIQUE_NAME`,
        // and the 2026-11-07 eMondrian capture declares it in `HierarchyInfo`
        // *after* `DisplayInfo`, then carries it on every member that has a
        // parent — the `(All)` member has none and omits the element.
        let mut all = member("Product", "All Products");
        all.unique_name = "[Product].[All Products]".to_string();
        all.level_name = "[Product].[(All)]".to_string();
        all.level_number = 0;
        let mut child = member("Product", "Brand A");
        child.unique_name = "[Product].[Brand A]".to_string();
        child.level_name = "[Product].[Brand]".to_string();
        child.level_number = 1;
        child.parent_unique_name = Some("[Product].[All Products]".to_string());
        let cs = Cellset {
            cube_name: "Sales".to_string(),
            axes: vec![Axis {
                name: "Axis0".to_string(),
                hierarchies: vec!["[Product]".to_string()],
                tuples: vec![vec![all], vec![child]],
                properties: vec!["PARENT_UNIQUE_NAME".to_string()],
            }],
            cells: vec![cell(Some(21.0)), cell(Some(11.0))],
            slicer: None,
            measure_formats: vec![None],
            cell_properties: Vec::new(),
        };
        let xml = encode(&cs);
        // Declared last, after DisplayInfo, in the axis's HierarchyInfo.
        let display = xml
            .rfind("<DisplayInfo name=\"[Product].[DISPLAY_INFO]\"")
            .expect("DisplayInfo declaration");
        let parent_decl = xml
            .find("<PARENT_UNIQUE_NAME name=\"[Product].[PARENT_UNIQUE_NAME]\"")
            .expect("PARENT_UNIQUE_NAME declaration");
        let close = xml[display..]
            .find("</HierarchyInfo>")
            .map(|i| display + i)
            .expect("close");
        assert!(
            parent_decl > display && parent_decl < close,
            "declared after DisplayInfo inside the same HierarchyInfo:\n{xml}"
        );
        // Carried on the member that has a parent...
        assert!(
            xml.contains("<PARENT_UNIQUE_NAME>[Product].[All Products]</PARENT_UNIQUE_NAME>"),
            "{xml}"
        );
        // ... and not on the `(All)` member, which has none.
        let all_block = &xml[xml.find("<UName>[Product].[All Products]</UName>").unwrap()..];
        let all_block = &all_block[..all_block.find("</Member>").unwrap()];
        assert!(
            !all_block.contains("<PARENT_UNIQUE_NAME>"),
            "the (All) member must omit PARENT_UNIQUE_NAME:{all_block}"
        );
    }

    #[test]
    fn parent_unique_name_is_absent_when_the_axis_did_not_ask_for_it() {
        // A client that does not request the property must not have it
        // declared: the member property list is read positionally.
        let cellset = cellset();
        let xml = encode(&cellset);
        assert!(
            !xml.contains("PARENT_UNIQUE_NAME name=\"[Time].[PARENT_UNIQUE_NAME]\""),
            "{xml}"
        );
        assert!(
            !xml.contains("<PARENT_UNIQUE_NAME>"),
            "no requested property, no member element:\n{xml}"
        );
    }

    /// Excel's pivot-cache refresh asks for cell properties:
    /// `CELL PROPERTIES VALUE, FORMAT_STRING, LANGUAGE, BACK_COLOR, FORE_COLOR,
    /// FONT_FLAGS`. The 2026-11-07 eMondrian capture of that same statement
    /// declares all five in `CellInfo` — in the order the client asked — and
    /// materializes only `Value`, `FormatString` and `FontFlags` per cell. The
    /// declared-but-unmaterialized properties are the point: a client that asked
    /// for them reads them out of the cell, and a declaration we drop leaves it
    /// with a column it cannot fill.
    #[test]
    fn requested_cell_properties_are_declared_and_materialized() {
        let mut cs = cellset();
        cs.cell_properties = [
            "VALUE",
            "FORMAT_STRING",
            "LANGUAGE",
            "BACK_COLOR",
            "FORE_COLOR",
            "FONT_FLAGS",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let xml = encode(&cs);
        for (element, name, ty) in [
            ("Value", "VALUE", ""),
            ("FormatString", "FORMAT_STRING", "xsd:string"),
            ("Language", "LANGUAGE", "xsd:unsignedInt"),
            ("BackColor", "BACK_COLOR", "xsd:unsignedInt"),
            ("ForeColor", "FORE_COLOR", "xsd:unsignedInt"),
            ("FontFlags", "FONT_FLAGS", "xsd:int"),
        ] {
            let expected = if ty.is_empty() {
                format!("<{element} name=\"{name}\"/>")
            } else {
                format!("<{element} name=\"{name}\" type=\"{ty}\"/>")
            };
            assert!(xml.contains(&expected), "missing {expected}: {xml}");
        }
        // Declared in the order the client asked for them.
        let value = xml.find("<Value name=\"VALUE\"/>").unwrap();
        let fmt = xml.find("<FormatString name=\"FORMAT_STRING\"").unwrap();
        let lang = xml.find("<Language name=\"LANGUAGE\"").unwrap();
        let flags = xml.find("<FontFlags name=\"FONT_FLAGS\"").unwrap();
        assert!(value < fmt && fmt < lang && lang < flags, "order: {xml}");
        // FORMATTED_VALUE was not asked for, so it is not declared.
        assert!(!xml.contains("FORMATTED_VALUE"), "{xml}");
        // Materialized: value, format string and font flags.
        let cell0 = xml.find("<Cell CellOrdinal=\"0\">").unwrap();
        let cell1 = xml.find("<Cell CellOrdinal=\"1\">").unwrap();
        let cell = &xml[cell0..cell1];
        assert!(cell.contains("<Value xsi:type=\"xsd:double\">16</Value>"), "{cell}");
        assert!(cell.contains("<FormatString>#,###</FormatString>"), "{cell}");
        assert!(cell.contains("<FontFlags>0</FontFlags>"), "{cell}");
        assert!(!cell.contains("<FmtValue"), "{cell}");
    }

    /// No `CELL PROPERTIES` clause: Mondrian's own default, which is what the
    /// everyday corpus statements get and what the golden files were captured
    /// against — `VALUE` + `FORMATTED_VALUE`.
    #[test]
    fn no_cell_properties_falls_back_to_value_and_formatted_value() {
        let xml = encode(&cellset());
        let cellinfo = &xml[xml.find("<CellInfo>").unwrap()..xml.find("</CellInfo>").unwrap()];
        assert!(cellinfo.contains("<Value name=\"VALUE\"/>"), "{cellinfo}");
        assert!(
            cellinfo.contains("<FmtValue name=\"FORMATTED_VALUE\" type=\"xsd:string\"/>"),
            "{cellinfo}"
        );
        assert!(!cellinfo.contains("FONT_FLAGS"), "{cellinfo}");
        let cell0 = xml.find("<Cell CellOrdinal=\"0\">").unwrap();
        let cell1 = xml.find("<Cell CellOrdinal=\"1\">").unwrap();
        let cell = &xml[cell0..cell1];
        assert!(cell.contains("<Value xsi:type=\"xsd:double\">16</Value>"), "{cell}");
        assert!(cell.contains("<FmtValue>16</FmtValue>"), "{cell}");
    }
}
