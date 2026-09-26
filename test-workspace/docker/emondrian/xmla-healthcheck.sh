#!/bin/sh
# eMondrian healthcheck: GET /emondrian/xmla returns 404 (the servlet only
# answers SOAP POST), so probe with a minimal Discover request instead.
set -e
curl -sf -X POST http://localhost:8080/emondrian/xmla \
  -H 'Content-Type: text/xml' \
  -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Discover"' \
  -d @/usr/local/bin/xmla-discover-cubes.xml \
  | grep -q '<CUBE_NAME>'
