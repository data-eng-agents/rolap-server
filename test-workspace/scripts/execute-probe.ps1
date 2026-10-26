param(
    [string]$Name = "schema-data",
    [string]$Statement = "Sales",
    [string]$ExtraProperties = "<Content>SchemaData</Content><Format>Tabular</Format><DbpropMsmdFlattened2>false</DbpropMsmdFlattened2><SafetyOptions>2</SafetyOptions><Dialect>SQL</Dialect><LocaleIdentifier>1033</LocaleIdentifier>",
    [string]$EmondrianUrl = "http://localhost:8080/emondrian/xmla",
    [string]$RolapUrl = "http://127.0.0.1:8081/xmla",
    [string]$User = "studio",
    [string]$Password = "s3cret"
)

# Replay one Execute against both servers. Used to pin the "schema rowset over
# Execute" request MSOLAP makes when an Excel pivot cache is created: it asks
# for the cube's schema with Format=Tabular / Dialect=SQL rather than sending
# MDX, and a Multidimensional MDDataSet answer makes Excel fail with 0x800A03EC.
$body = '<?xml version="1.0" encoding="UTF-8"?>' +
    '<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">' +
    '<soap:Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis">' +
    "<Command><Statement>$Statement</Statement></Command>" +
    "<Properties><PropertyList><Catalog>FoodMart</Catalog>$ExtraProperties</PropertyList></Properties>" +
    '</Execute></soap:Body></soap:Envelope>'

$soapPath = Join-Path $env:TEMP "$Name-soap.xml"
Set-Content -Path $soapPath -Value $body -Encoding UTF8

$ref = Join-Path $env:TEMP "$Name-ref.xml"
$ours = Join-Path $env:TEMP "$Name-ours.xml"
$action = 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Execute"'

curl.exe -s --max-time 180 -X POST $EmondrianUrl -H "Content-Type: text/xml" -H $action `
    --data-binary "@$soapPath" -o $ref
curl.exe -s --max-time 180 -u "${User}:${Password}" -X POST $RolapUrl -H "Content-Type: text/xml" -H $action `
    --data-binary "@$soapPath" -o $ours

Get-Item $ref, $ours | Select-Object Name, Length
