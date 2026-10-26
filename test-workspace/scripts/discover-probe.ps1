param(
    [string]$Name = "discover",
    [string]$RequestType = "DISCOVER_PROPERTIES",
    [string]$Restrictions = "",
    [string]$PropertyList = "",
    [string]$EmondrianUrl = "http://localhost:8080/emondrian/xmla",
    [string]$RolapUrl = "http://127.0.0.1:8081/xmla",
    [string]$User = "studio",
    [string]$Password = "s3cret"
)

# Post the same Discover to the eMondrian oracle and to rolap-server and write
# both responses, so the difference is evidence rather than a guess.
$body = '<?xml version="1.0" encoding="UTF-8"?>' +
    '<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">' +
    '<soap:Body><Discover xmlns="urn:schemas-microsoft-com:xml-analysis">' +
    "<RequestType>$RequestType</RequestType>" +
    "<Restrictions>$Restrictions</Restrictions>" +
    "<Properties><PropertyList>$PropertyList</PropertyList></Properties>" +
    '</Discover></soap:Body></soap:Envelope>'

$soapPath = Join-Path $env:TEMP "$Name-soap.xml"
Set-Content -Path $soapPath -Value $body -Encoding UTF8

$ref = Join-Path $env:TEMP "$Name-ref.xml"
$ours = Join-Path $env:TEMP "$Name-ours.xml"

$action = 'SOAPAction: "urn:schemas-microsoft-com:xml-analysis:Discover"'

curl.exe -s --max-time 180 -X POST $EmondrianUrl -H "Content-Type: text/xml" -H $action `
    --data-binary "@$soapPath" -o $ref
curl.exe -s --max-time 180 -u "${User}:${Password}" -X POST $RolapUrl -H "Content-Type: text/xml" -H $action `
    --data-binary "@$soapPath" -o $ours

Get-Item $ref, $ours | Select-Object Name, Length
