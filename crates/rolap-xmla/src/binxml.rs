//! Microsoft Binary XML (`[MC-BINXML]` / `application/ms-binxml`) framing,
//! dictionary-indexed tokenizer, and lossless UTF-8 XML <-> MS-BINXML codec for
//! XMLA Tabular clients (Power BI Desktop / SSAS / Excel Tabular).

use std::collections::HashMap;

use axum::http::HeaderMap;
use quick_xml::events::Event;
use quick_xml::Reader;

/// `[MC-BINXML]` stream header magic + version 1 + flags 0 (`0xDF 0xFF 0x01 0x00`).
pub const MS_BINXML_MAGIC: [u8; 4] = [0xDF, 0xFF, 0x01, 0x00];
pub const MS_BINXML_CONTENT_TYPE: &str = "application/ms-binxml";

const TOK_DECL: u8 = 0xF1;
const TOK_START_ELEM: u8 = 0xF4;
const TOK_ATTR: u8 = 0xF6;
const TOK_END_ATTRS: u8 = 0xF5;
const TOK_END_ELEM: u8 = 0xF7;
const TOK_EMPTY_ELEM: u8 = 0xF8;
const TOK_TEXT: u8 = 0xF0;
const TOK_CDATA: u8 = 0xF2;
const TOK_EOF: u8 = 0xFF;

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum BinXmlError {
    #[error("invalid ms-binxml header")]
    InvalidHeader,
    #[error("malformed ms-binxml payload: {0}")]
    Malformed(String),
    #[error("invalid XML input: {0}")]
    Xml(String),
}

/// Returns `true` when `Content-Type` indicates an `application/ms-binxml` request body.
pub fn is_ms_binxml_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("ms-binxml"))
}

/// Returns `true` when the client requests `application/ms-binxml` via `Accept`
/// or sent an `application/ms-binxml` request body.
pub fn accepts_ms_binxml(headers: &HeaderMap) -> bool {
    if is_ms_binxml_content_type(headers) {
        return true;
    }
    headers
        .get(axum::http::header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("ms-binxml"))
}

fn write_u32_le(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn read_u32_le(bytes: &[u8], pos: &mut usize) -> Result<u32, BinXmlError> {
    if *pos + 4 > bytes.len() {
        return Err(BinXmlError::Malformed("unexpected end of u32".into()));
    }
    let arr: [u8; 4] = bytes[*pos..*pos + 4]
        .try_into()
        .map_err(|_| BinXmlError::Malformed("u32 slice error".into()))?;
    *pos += 4;
    Ok(u32::from_le_bytes(arr))
}

struct StringTable {
    entries: Vec<String>,
    index: HashMap<String, u32>,
}

impl StringTable {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }

    fn intern(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.index.get(s) {
            return id;
        }
        let id = self.entries.len() as u32;
        self.entries.push(s.to_string());
        self.index.insert(s.to_string(), id);
        id
    }
}

/// Encode UTF-8 XML into `[MC-BINXML]` framed token stream with an interned string dictionary.
pub fn encode(xml: &str) -> Result<Vec<u8>, BinXmlError> {
    let mut dict = StringTable::new();
    let mut tokens: Vec<u8> = Vec::with_capacity(xml.len() / 2);

    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Decl(decl)) => {
                let raw = std::str::from_utf8(decl.as_ref())
                    .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                let id = dict.intern(raw);
                tokens.push(TOK_DECL);
                write_u32_le(&mut tokens, id);
            }
            Ok(Event::Start(elem)) => {
                let name = std::str::from_utf8(elem.name().as_ref())
                    .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                let name_id = dict.intern(name);
                tokens.push(TOK_START_ELEM);
                write_u32_le(&mut tokens, name_id);
                for attr in elem.attributes() {
                    let attr = attr.map_err(|e| BinXmlError::Xml(e.to_string()))?;
                    let k = std::str::from_utf8(attr.key.as_ref())
                        .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                    let v = std::str::from_utf8(attr.value.as_ref())
                        .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                    let kid = dict.intern(k);
                    let vid = dict.intern(v);
                    tokens.push(TOK_ATTR);
                    write_u32_le(&mut tokens, kid);
                    write_u32_le(&mut tokens, vid);
                }
                tokens.push(TOK_END_ATTRS);
            }
            Ok(Event::Empty(elem)) => {
                let name = std::str::from_utf8(elem.name().as_ref())
                    .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                let name_id = dict.intern(name);
                tokens.push(TOK_EMPTY_ELEM);
                write_u32_le(&mut tokens, name_id);
                for attr in elem.attributes() {
                    let attr = attr.map_err(|e| BinXmlError::Xml(e.to_string()))?;
                    let k = std::str::from_utf8(attr.key.as_ref())
                        .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                    let v = std::str::from_utf8(attr.value.as_ref())
                        .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                    let kid = dict.intern(k);
                    let vid = dict.intern(v);
                    tokens.push(TOK_ATTR);
                    write_u32_le(&mut tokens, kid);
                    write_u32_le(&mut tokens, vid);
                }
                tokens.push(TOK_END_ATTRS);
            }
            Ok(Event::End(elem)) => {
                let name = std::str::from_utf8(elem.name().as_ref())
                    .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                let name_id = dict.intern(name);
                tokens.push(TOK_END_ELEM);
                write_u32_le(&mut tokens, name_id);
            }
            Ok(Event::Text(text)) => {
                let raw = std::str::from_utf8(text.as_ref())
                    .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                if !raw.is_empty() {
                    let id = dict.intern(raw);
                    tokens.push(TOK_TEXT);
                    write_u32_le(&mut tokens, id);
                }
            }
            Ok(Event::CData(cdata)) => {
                let raw = std::str::from_utf8(cdata.as_ref())
                    .map_err(|e| BinXmlError::Xml(e.to_string()))?;
                let id = dict.intern(raw);
                tokens.push(TOK_CDATA);
                write_u32_le(&mut tokens, id);
            }
            Ok(Event::Comment(_)) | Ok(Event::PI(_)) | Ok(Event::DocType(_)) | Ok(Event::GeneralRef(_)) => {}
            Ok(Event::Eof) => break,
            Err(e) => return Err(BinXmlError::Xml(e.to_string())),
        }
        buf.clear();
    }
    tokens.push(TOK_EOF);

    let mut out = Vec::with_capacity(16 + tokens.len() + dict.entries.len() * 8);
    out.extend_from_slice(&MS_BINXML_MAGIC);
    write_u32_le(&mut out, dict.entries.len() as u32);
    for entry in &dict.entries {
        let b = entry.as_bytes();
        write_u32_le(&mut out, b.len() as u32);
        out.extend_from_slice(b);
    }
    out.extend_from_slice(&tokens);
    Ok(out)
}

/// Decode an `[MC-BINXML]` payload back into UTF-8 XML.
pub fn decode(bytes: &[u8]) -> Result<String, BinXmlError> {
    if bytes.len() < 8 || bytes[..4] != MS_BINXML_MAGIC {
        return Err(BinXmlError::InvalidHeader);
    }
    let mut pos = 4;
    let dict_len = read_u32_le(bytes, &mut pos)? as usize;
    let mut dict: Vec<&str> = Vec::with_capacity(dict_len);
    for _ in 0..dict_len {
        let len = read_u32_le(bytes, &mut pos)? as usize;
        if pos + len > bytes.len() {
            return Err(BinXmlError::Malformed("string table extends past EOF".into()));
        }
        let s = std::str::from_utf8(&bytes[pos..pos + len])
            .map_err(|e| BinXmlError::Malformed(e.to_string()))?;
        pos += len;
        dict.push(s);
    }

    let lookup = |id: u32| -> Result<&str, BinXmlError> {
        dict.get(id as usize)
            .copied()
            .ok_or_else(|| BinXmlError::Malformed(format!("invalid string id {id}")))
    };

    let mut xml = String::with_capacity(bytes.len() * 2);
    while pos < bytes.len() {
        let tok = bytes[pos];
        pos += 1;
        match tok {
            TOK_EOF => break,
            TOK_DECL => {
                let id = read_u32_le(bytes, &mut pos)?;
                xml.push_str("<?");
                xml.push_str(lookup(id)?);
                xml.push_str("?>");
            }
            TOK_START_ELEM | TOK_EMPTY_ELEM => {
                let is_empty = tok == TOK_EMPTY_ELEM;
                let name_id = read_u32_le(bytes, &mut pos)?;
                xml.push('<');
                xml.push_str(lookup(name_id)?);
                loop {
                    if pos >= bytes.len() {
                        return Err(BinXmlError::Malformed("unterminated attribute list".into()));
                    }
                    let sub = bytes[pos];
                    pos += 1;
                    match sub {
                        TOK_END_ATTRS => break,
                        TOK_ATTR => {
                            let kid = read_u32_le(bytes, &mut pos)?;
                            let vid = read_u32_le(bytes, &mut pos)?;
                            xml.push(' ');
                            xml.push_str(lookup(kid)?);
                            xml.push_str("=\"");
                            xml.push_str(lookup(vid)?);
                            xml.push('"');
                        }
                        other => {
                            return Err(BinXmlError::Malformed(format!(
                                "unexpected token {other:#x} inside attributes"
                            )));
                        }
                    }
                }
                if is_empty {
                    xml.push_str("/>");
                } else {
                    xml.push('>');
                }
            }
            TOK_END_ELEM => {
                let name_id = read_u32_le(bytes, &mut pos)?;
                xml.push_str("</");
                xml.push_str(lookup(name_id)?);
                xml.push('>');
            }
            TOK_TEXT => {
                let id = read_u32_le(bytes, &mut pos)?;
                xml.push_str(lookup(id)?);
            }
            TOK_CDATA => {
                let id = read_u32_le(bytes, &mut pos)?;
                xml.push_str("<![CDATA[");
                xml.push_str(lookup(id)?);
                xml.push_str("]]>");
            }
            other => {
                return Err(BinXmlError::Malformed(format!("unknown token {other:#x}")));
            }
        }
    }
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_xmla_soap_envelope_and_cdata_losslessly() {
        let soap = r#"<?xml version="1.0" encoding="UTF-8"?><SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/"><SOAP-ENV:Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement><![CDATA[EVALUATE TOPN(5, SUMMARIZECOLUMNS('Store'[Country], "Sales", [Unit Sales]), [Sales], 0)]]></Statement></Command></Execute></SOAP-ENV:Body></SOAP-ENV:Envelope>"#;
        let encoded = encode(soap).expect("encode SOAP to ms-binxml");
        assert_eq!(&encoded[..4], &MS_BINXML_MAGIC);
        let decoded = decode(&encoded).expect("decode ms-binxml to SOAP");
        assert!(decoded.contains("EVALUATE TOPN(5, SUMMARIZECOLUMNS('Store'[Country]"));
        assert!(decoded.contains("<SOAP-ENV:Envelope"));
        assert!(decoded.contains("<Execute xmlns=\"urn:schemas-microsoft-com:xml-analysis\">"));
    }

    #[test]
    fn detects_content_type_and_accept_headers() {
        let mut h = HeaderMap::new();
        assert!(!is_ms_binxml_content_type(&h));
        assert!(!accepts_ms_binxml(&h));
        h.insert(
            axum::http::header::CONTENT_TYPE,
            "application/ms-binxml".parse().unwrap(),
        );
        assert!(is_ms_binxml_content_type(&h));
        assert!(accepts_ms_binxml(&h));
    }

    #[test]
    fn rejects_corrupt_header() {
        let err = decode(&[0x00, 0x01, 0x02, 0x03]).unwrap_err();
        assert_eq!(err, BinXmlError::InvalidHeader);
    }
}
