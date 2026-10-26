param(
    [string]$Out = "$env:TEMP\rowsets",
    [string]$Url = 'http://127.0.0.1:8081/xmla',
    [string]$User = 'studio',
    [string]$Password = 's3cret'
)

# Dump each cube-scoped rowset to a file so scripts/_tmp_empties.py (or a diff
# against a proxy capture) can inspect the shape.
$types = @(
    'MDSCHEMA_CUBES', 'MDSCHEMA_MEASURES', 'MDSCHEMA_DIMENSIONS',
    'MDSCHEMA_HIERARCHIES', 'MDSCHEMA_LEVELS', 'MDSCHEMA_MEMBERS',
    'MDSCHEMA_PROPERTIES', 'MDSCHEMA_SETS', 'MDSCHEMA_MEASUREGROUPS'
)

New-Item -ItemType Directory -Force -Path $Out | Out-Null
foreach ($t in $types) {
    $body = '<?xml version="1.0"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><Discover xmlns="urn:schemas-microsoft-com:xml-analysis">' +
        "<RequestType>$t</RequestType><Restrictions><RestrictionList><CUBE_NAME>Sales</CUBE_NAME></RestrictionList></Restrictions>" +
        '<Properties><PropertyList><Catalog>FoodMart</Catalog></PropertyList></Properties></Discover></soap:Body></soap:Envelope>'
    $soap = Join-Path $env:TEMP "$t-soap.xml"
    Set-Content -Path $soap -Value $body -Encoding UTF8
    $file = Join-Path $Out "$t.xml"
    curl.exe -s -u "${User}:${Password}" -X POST $Url -H "Content-Type: text/xml" `
        -H 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Discover"' `
        --data-binary "@$soap" -o $file
    "{0,-24} {1,8} B" -f $t, (Get-Item $file).Length
}
