# Read every rowset rolap-server serves through the real ADOMD.NET client.
#
# Why this exists: ADOMD accepting a rowset does NOT mean the client accepts
# it. ADOMD builds a DataSet from the schema *we* send, so it tolerates a
# missing or misordered column; MSOLAP's rowset store reads positionally
# against a fixed expectation and rejects it with
#
#   "the schema of the store declared that a column never contain null values
#    but a null value specified"
#
# That is why this probe passing is necessary but not sufficient -- use it to
# rule out a transport/auth/XML problem, and `rowset-diff.ps1` to compare the
# shape against the eMondrian oracle.
#
# Usage (needs rolap-server on :8081 with credentials):
#
#   powershell -ExecutionPolicy Bypass -File test-workspace/scripts/adomd-probe.ps1
#   ... -DataSource "http://localhost:8081/xmla" -Catalog FoodMart -User studio -Password s3cret
#
# Exit code 1 only if the connection itself fails. Per-rowset failures are
# printed with their full exception chain and the run continues.

param(
    [string]$Asm = "C:\Program Files\Microsoft.NET\ADOMD.NET\160\Microsoft.AnalysisServices.AdomdClient.dll",
    [string]$DataSource = "http://localhost:8081/xmla",
    [string]$Catalog = "FoodMart",
    [string]$User = "studio",
    [string]$Password = "s3cret"
)

$ErrorActionPreference = "Continue"

# Load by path when the 160 build is present, otherwise fall back to the GAC.
# Both resolve to assembly version 15.0.0.0 (product 19.84.x), so this is the
# same client either way.
if (Test-Path $Asm) {
    $loaded = [System.Reflection.Assembly]::LoadFrom($Asm)
}
else {
    $loaded = [System.Reflection.Assembly]::Load("Microsoft.AnalysisServices.AdomdClient, Version=15.0.0.0, Culture=neutral, PublicKeyToken=89845dcd8080cc91")
}
"ADOMD loaded: $($loaded.Location) v$($loaded.GetName().Version)"

$conn = New-Object Microsoft.AnalysisServices.AdomdClient.AdomdConnection
$conn.ConnectionString = "Data Source=$DataSource;Initial Catalog=$Catalog;User ID=$User;Password=$Password"
try {
    $conn.Open()
    "OPEN OK: state=$($conn.State) server=$($conn.ServerVersion)"
}
catch {
    "OPEN FAILED: $($_.Exception.GetType().FullName): $($_.Exception.Message)"
    $ie = $_.Exception.InnerException
    while ($ie) { "  inner: $($ie.GetType().FullName): $($ie.Message)"; $ie = $ie.InnerException }
    exit 1
}

$sets = @(
    'DISCOVER_SCHEMA_ROWSETS', 'DISCOVER_PROPERTIES', 'DISCOVER_LITERALS',
    'DBSCHEMA_CATALOGS', 'DBSCHEMA_TABLES', 'DISCOVER_DATASOURCES',
    'MDSCHEMA_CUBES', 'MDSCHEMA_MEASURES', 'MDSCHEMA_DIMENSIONS',
    'MDSCHEMA_HIERARCHIES', 'MDSCHEMA_LEVELS', 'MDSCHEMA_MEASUREGROUPS',
    'MDSCHEMA_MEASUREGROUP_DIMENSIONS', 'MDSCHEMA_PROPERTIES', 'MDSCHEMA_SETS',
    'MDSCHEMA_MEMBERS'
)

$failed = 0
foreach ($s in $sets) {
    try {
        $ds = $conn.GetSchemaDataSet($s, $null)
        $t = $ds.Tables[0]
        "OK    {0,-32} rows={1} cols={2}" -f $s, $t.Rows.Count, $t.Columns.Count
    }
    catch {
        $failed++
        "FAIL  {0,-32} {1}: {2}" -f $s, $_.Exception.GetType().FullName, $_.Exception.Message
        $ie = $_.Exception.InnerException
        while ($ie) { "        inner: $($ie.GetType().FullName): $($ie.Message)"; $ie = $ie.InnerException }
        if ($_.Exception.StackTrace) {
            ($_.Exception.StackTrace -split "`n")[0..3] | ForEach-Object { "        at $_" }
        }
    }
}

$conn.Close()
""
"$failed of $($sets.Count) rowsets failed."
exit 0
