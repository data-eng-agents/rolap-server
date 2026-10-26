#!/usr/bin/env python
"""Capture the eMondrian oracle's XMLA rowset surface into a markdown reference.

    python scripts/oracle-rowset-capture.py
    python scripts/oracle-rowset-capture.py --out docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md

eMondrian is the control for every XMLA interop decision in this repo (see
AGENTS.md): our `Discover` answers are byte-shape copies of what it serves.
This script asks the live control server for every rowset it advertises and
records, per rowset:

  * the registered SchemaGuid and the Description the oracle reports,
  * the full restriction list with each restriction's `xsd:` type -- the part
    MSOLAP reads to decide whether a rowset is usable at all,
  * every `xsd:schema` field in declaration order, with its `sql:field`
    attribute, so schema/row agreement can be diffed,
  * the rows it returns for the compat cube (truncated beyond
    `--max-rows`, with the omitted count recorded).

Why a script and not a hand-written doc: a hand-copied table drifts silently
the first time the oracle is upgraded or the capture is taken from a different
FoodMart build. Re-run this and diff the doc instead.

The capture is read-only: it sends `Discover` requests only. Run it with the
compat stack up:

    docker compose -f test-workspace/docker-compose.test.yml up -d emondrian
"""

import argparse
import datetime
import http.client
import xml.etree.ElementTree as ET
from urllib.parse import urlsplit

ENDPOINT = "http://127.0.0.1:8080/emondrian/xmla"
CATALOG = "FoodMart"
CUBE = "Sales"

NS = "{urn:schemas-microsoft-com:xml-analysis}"
XSD = "{http://www.w3.org/2001/XMLSchema}"
SQL = "{urn:schemas-microsoft-com:xml-sql}"
ROWSET_NS = "{urn:schemas-microsoft-com:xml-analysis:rowset}"

# Rowsets our server answers with data, in the order MSOLAP walks them on the
# pivot path; the rest of the advertised catalogue is still captured, but these
# are the ones whose rows are worth a full table in the doc.
DATA_ROWSETS = [
    "MDSCHEMA_CUBES",
    "MDSCHEMA_DIMENSIONS",
    "MDSCHEMA_HIERARCHIES",
    "MDSCHEMA_LEVELS",
    "MDSCHEMA_MEASURES",
    "MDSCHEMA_MEASUREGROUPS",
    "MDSCHEMA_MEASUREGROUP_DIMENSIONS",
    "MDSCHEMA_PROPERTIES",
    "MDSCHEMA_MEMBERS",
    "MDSCHEMA_SETS",
]


def soap_body(request_type, restrictions=(), properties=()):
    restriction_list = "".join(
        "<%s>%s</%s>" % (key, value, key) for key, value in restrictions
    )
    property_list = "".join(properties)
    return (
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">'
        "<soap:Body><Discover "
        'xmlns="urn:schemas-microsoft-com:xml-analysis">'
        "<RequestType>%s</RequestType>"
        "<Restrictions><RestrictionList>%s</RestrictionList></Restrictions>"
        "<Properties><PropertyList>%s</PropertyList></Properties>"
        "</Discover></soap:Body></soap:Envelope>"
    ) % (request_type, restriction_list, property_list)


class Oracle:
    """One Discover call against the control server, no proxy in the way."""

    def __init__(self, endpoint):
        parts = urlsplit(endpoint)
        self.host = parts.hostname
        self.port = parts.port
        self.path = parts.path

    def discover(self, request_type, restrictions=(), properties=()):
        body = soap_body(request_type, restrictions, properties)
        conn = http.client.HTTPConnection(self.host, self.port, timeout=180)
        try:
            conn.request(
                "POST",
                self.path,
                body=body.encode("utf-8"),
                headers={
                    "Content-Type": "text/xml; charset=utf-8",
                    "SOAPAction": '"urn:schemas-microsoft-com:xml-analysis:Discover"',
                },
            )
            response = conn.getresponse()
            payload = response.read()
        finally:
            conn.close()
        return payload


def fault(payload):
    root = ET.fromstring(payload)
    node = root.iter("%sfaultstring" % NS)
    for element in node:
        return element.text or ""
    return None


def rowset(payload):
    """(`schema` element, `[row dict]`) from a Discover response.

    `<root>` and `<row>` live in the *rowset* namespace
    (`urn:schemas-microsoft-com:xml-analysis:rowset`), while the `xsd:schema`
    inside them is in the XML Schema namespace -- so they cannot share a prefix.
    """
    root = ET.fromstring(payload)
    schema = None
    for element in root.iter(XSD + "schema"):
        schema = element
        break
    rows = []
    for row in root.iter(ROWSET_NS + "row"):
        rows.append(
            {child.tag.rsplit("}", 1)[-1]: (child.text or "") for child in row}
        )
    return schema, rows


def schema_fields(schema):
    """Every column of the `row` complexType, in declaration order."""
    fields = []
    if schema is None:
        return fields
    for complex_type in schema.iter("%scomplexType" % XSD):
        if complex_type.get("name") != "row":
            continue
        for element in complex_type.iter("%selement" % XSD):
            name = element.get("name")
            fields.append(
                {
                    "element": name,
                    "sql_field": element.get(SQL + "field", ""),
                    "type": element.get("type", ""),
                    "min_occurs": element.get("minOccurs", "1"),
                }
            )
    return fields


def catalogue(payload):
    """Parse `DISCOVER_SCHEMA_ROWSETS` rows, keeping the nested restrictions.

    A rowset row is the one row shape with repeating nested elements:
    `<Restrictions><Name>..</Name><Type>..</Type></Restrictions>`. The flat
    row parser used everywhere else drops those children, so this keeps them.
    """
    root = ET.fromstring(payload)
    rows = []
    for row in root.iter(ROWSET_NS + "row"):
        entry = {}
        restrictions = []
        for child in row:
            tag = child.tag.rsplit("}", 1)[-1]
            if tag == "Restrictions":
                name = ""
                type_ = ""
                for pair in child:
                    inner = pair.tag.rsplit("}", 1)[-1]
                    if inner == "Name":
                        name = norm(pair.text)
                    elif inner == "Type":
                        type_ = norm(pair.text)
                restrictions.append((name, type_))
            else:
                entry[tag] = child.text or ""
        entry["Restrictions"] = restrictions
        rows.append(entry)
    return rows


def restrictions_of(row):
    """`[(name, type)]` from a catalogue row, in advertised order."""
    return row.get("Restrictions", [])


def norm(value):
    return (value or "").strip()


def cell(value, limit=300):
    value = norm(value)
    if len(value) > limit:
        return value[: limit - 1] + "\u2026"
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default="docs/EMONDRIAN-XMLA-ROWSET-REFERENCE.md")
    parser.add_argument("--max-rows", type=int, default=40)
    parser.add_argument("--endpoint", default=ENDPOINT)
    parser.add_argument("--catalog", default=CATALOG)
    parser.add_argument("--cube", default=CUBE)
    args = parser.parse_args()

    oracle = Oracle(args.endpoint)
    captured = datetime.date.today().isoformat()
    out = []
    write = out.append

    write("# eMondrian XMLA reference (the interop oracle)")
    write("")
    write(
        "Generated by `scripts/oracle-rowset-capture.py` on %s against `%s`, "
        "catalog `%s`, cube `%s`." % (captured, args.endpoint, args.catalog, args.cube)
    )
    write("")
    write(
        "This is the control surface every `Discover` answer in "
        "`crates/rolap-xmla/src/discover.rs` is a byte-shape copy of. When an Excel "
        "interop change is on the table, diff this doc against the response the "
        "server gives: a difference that is not deliberate is a compatibility break, "
        "because MSOLAP's decision to *continue* a schema walk (rather than abandon "
        "the connection) is driven by exactly the fields, restriction lists and "
        "restriction types recorded here."
    )
    write("")
    write(
        "Re-run the script rather than editing this file by hand; the capture is "
        "read-only (`Discover` requests only) and needs the compat stack up "
        "(`docker compose -f test-workspace/docker-compose.test.yml up -d emondrian`)."
    )
    write("")

    # ---- the catalogue: which rowsets exist, and what narrows each ----
    payload = oracle.discover("DISCOVER_SCHEMA_ROWSETS")
    if fault(payload):
        raise SystemExit("oracle faulted: %s" % fault(payload))
    catalogue_rows = catalogue(payload)
    write("## Rowset catalogue (`DISCOVER_SCHEMA_ROWSETS`)")
    write("")
    write(
        "%d rowsets, in the oracle's own order. The `Restrictions` column is the "
        "part MSOLAP reads before it decides which schema calls to make: a "
        "restriction it may send must be advertised here with the type the oracle "
        "expects, or the server faults on a request the client is entitled to send."
        % len(catalogue_rows)
    )
    write("")
    write("| # | SchemaName | SchemaGuid | Restrictions | Description |")
    write("| --- | --- | --- | --- | --- |")
    for index, row in enumerate(catalogue_rows, start=1):
        restrictions = restrictions_of(row)
        names = ", ".join(name for name, _ in restrictions)
        write(
            "| %d | %s | %s | %s | %s |"
            % (
                index,
                norm(row.get("SchemaName")),
                norm(row.get("SchemaGuid")),
                "`" + names + "`" if names else "",
                cell(row.get("Description"), 80),
            )
        )
    write("")
    write("### Restrictions with their `xsd:` types")
    write("")
    write("| SchemaName | Restriction | Type |")
    write("| --- | --- | --- |")
    for row in catalogue_rows:
        name = norm(row.get("SchemaName"))
        for restriction, type_ in restrictions_of(row):
            write("| %s | %s | %s |" % (name, restriction, type_))
    write("")

    # ---- the advertised rowset lists, with the restriction types per name ----
    by_name = {}
    for row in catalogue_rows:
        by_name[norm(row.get("SchemaName"))] = row

    # ---- per-rowset detail ----
    write("## Rowsets in detail")
    write("")
    order = [norm(row.get("SchemaName")) for row in catalogue_rows]
    for request_type in order:
        row = by_name.get(request_type, {})
        restrictions = restrictions_of(row)
        write("### %s" % request_type)
        write("")
        description = norm(row.get("Description"))
        if description:
            write("%s" % description)
            write("")
        if restrictions:
            write(
                "Restrictions: "
                + ", ".join(
                    "`%s` (%s)" % (name, type_ or "string")
                    for name, type_ in restrictions
                )
            )
            write("")
        write("SchemaGuid: `%s`" % norm(row.get("SchemaGuid")))
        write("")

        cube_scoped = any(
            key == "CUBE_NAME" for key, _ in restrictions
        )
        request_restrictions = [("CUBE_NAME", args.cube)] if cube_scoped else []
        request_properties = [("<Catalog>%s</Catalog>" % args.catalog)]
        try:
            payload = oracle.discover(
                request_type, request_restrictions, request_properties
            )
        except Exception as error:  # noqa: BLE001 - a capture, not a query path
            write("**Unreachable from here:** %s" % error)
            write("")
            continue
        if fault(payload):
            write("**Oracle faulted:** %s" % fault(payload))
            write("")
            continue

        schema, rows = rowset(payload)
        fields = schema_fields(schema)
        if fields:
            write("| # | element | sql:field | type | minOccurs |")
            write("| --- | --- | --- | --- | --- |")
            for index, field in enumerate(fields, start=1):
                write(
                    "| %d | %s | %s | %s | %s |"
                    % (
                        index,
                        field["element"],
                        field["sql_field"],
                        field["type"],
                        field["min_occurs"],
                    )
                )
            write("")
        else:
            write("_No `xsd:schema` in the answer._")
            write("")

        if not rows:
            write("No rows (honestly empty rowset).")
            write("")
            continue

        write("%d row%s." % (len(rows), "" if len(rows) == 1 else "s"))
        write("")
        shown = rows[: args.max_rows]
        for index, row in enumerate(shown, start=1):
            write("<details><summary>Row %d</summary>" % index)
            write("")
            write("| field | value |")
            write("| --- | --- |")
            for key, value in row.items():
                write("| %s | %s |" % (key, cell(value)))
            write("")
            write("</details>")
            write("")
        if len(rows) > len(shown):
            write(
                "_%d further row%s not shown (`--max-rows`)._" % (
                    len(rows) - len(shown),
                    "" if len(rows) - len(shown) == 1 else "s",
                )
            )
            write("")

    # ---- connection-shape rowsets Excel asks for first ----
    write("## Connection shape")
    write("")
    write(
        "What MSOLAP asks for before any cube metadata, in the order the captured "
        "conversations show it. These are not cube-scoped, so a wrong shape here "
        "ends the connection before the schema walk starts."
    )
    write("")
    for request_type in [
        "DISCOVER_DATASOURCES",
        "DISCOVER_PROPERTIES",
        "DISCOVER_LITERALS",
    ]:
        payload = oracle.discover(request_type)
        if fault(payload):
            write("### %s" % request_type)
            write("")
            write("**Oracle faulted:** %s" % fault(payload))
            write("")
            continue
        schema, rows = rowset(payload)
        fields = schema_fields(schema)
        write("### %s" % request_type)
        write("")
        write("%d rows." % len(rows))
        write("")
        if fields:
            write(
                "Fields: "
                + ", ".join(
                    "%s (`%s`)" % (field["element"], field["type"])
                    for field in fields
                )
            )
            write("")
        for index, row in enumerate(rows, start=1):
            values = "; ".join("%s=%s" % (key, cell(value)) for key, value in row.items())
            write("- row %d: %s" % (index, values))
        write("")

    write("## What our server must copy from here")
    write("")
    write(
        "1. **Every rowset the oracle advertises, and nothing else.** The list in "
        "`DISCOVER_SCHEMA_ROWSETS` is a contract in both directions: a rowset we "
        "advertise and then fault on is worse than one we hide, because MSOLAP asks "
        "for it by name. `advertised_rowsets_are_exactly_answerable_rowsets` in "
        "`crates/rolap-xmla/src/discover.rs` asserts the two halves match."
    )
    write(
        "2. **Restrictions with the oracle's `xsd:` types**, including `CUBE_SOURCE` "
        "differing per rowset (`xsd:int` on `MDSCHEMA_CUBES`, `xsd:unsignedShort` on "
        "`MDSCHEMA_HIERARCHIES`/`LEVELS`/`MEASURES`/`PROPERTIES`). A single "
        "restriction-to-type map cannot express that."
    )
    write(
        "3. **Every optional column emitted as a typed value, never as an empty "
        "element.** `<DIMENSION_IS_VISIBLE/>` is not a valid `xsd:boolean` and once "
        "aborted the whole metadata read."
    )
    write(
        "4. **`sql:field` equal to the element name on every column** -- MSOLAP "
        "validates the inline schema and rejects a mismatch outright."
    )

    document = "\n".join(out).rstrip() + "\n"
    with open(args.out, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(document)
    print("wrote %s (%d bytes, %d rowsets)" % (args.out, len(document), len(order)))


if __name__ == "__main__":
    main()
