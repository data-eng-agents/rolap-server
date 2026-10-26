param([string]$Mdx, [string]$Name = "probe")

$env_xml = @"
<?xml version="1.0" encoding="UTF-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><Execute xmlns="urn:schemas-microsoft-com:xml-analysis"><Command><Statement>$Mdx</Statement></Command><Properties><PropertyList><Catalog>FoodMart</Catalog><Format>Multidimensional</Format><AxisFormat>TupleFormat</AxisFormat></PropertyList></Properties></Execute></soap:Body></soap:Envelope>
"@

$soap = Join-Path $env:TEMP "$Name-soap.xml"
Set-Content -Path $soap -Value $env_xml -Encoding UTF8

$ref = Join-Path $env:TEMP "$Name-ref.xml"
$ours = Join-Path $env:TEMP "$Name-ours.xml"

curl.exe -s --max-time 180 -X POST "http://localhost:8080/emondrian/xmla" `
    -H "Content-Type: text/xml" `
    -H "SOAPAction: `"urn:schemas-microsoft-com:xml-analysis:Execute`"" `
    --data-binary "@$soap" -o $ref

curl.exe -s --max-time 180 -u studio:s3cret -X POST "http://localhost:8081/xmla" `
    -H "Content-Type: text/xml" `
    -H "SOAPAction: `"urn:schemas-microsoft-com:xml-analysis:Execute`"" `
    --data-binary "@$soap" -o $ours

Get-Item $ref, $ours | Select-Object Name, Length
