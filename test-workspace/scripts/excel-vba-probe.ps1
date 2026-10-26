# In-Excel MSOLAP probe.
#
# This exists because MSOLAP's COM class factory refuses CreateInstance with
# 0xC1030001 in every non-Office host on this machine (see
# docs/EXCEL-PROVIDER-0xC1030001.md). That can only be a process-identity or
# Click-to-Run virtualisation check, so the decisive experiment is to ask the
# provider from *inside* the real Excel process instead of from PowerShell.
#
# VBA runs in Excel's process, so `CreateObject("MSOLAP")` there exercises the
# exact code path a user's PivotTable takes. Returns the raw HRESULT rather
# than a boolean, because "which error" is the whole point.
param(
    [string]$XmlaUrl = 'http://127.0.0.1:8081/xmla',
    [string]$User = 'studio',
    [string]$Password = 's3cret',
    [string]$Catalog = 'Sales',
    [string]$Mdx = 'SELECT {[Measures].[Unit Sales]} ON COLUMNS FROM [Sales]',
    # eMondrian serves the same schema with no credentials at all, which makes
    # it the control: if Excel fails there too, the failure is this machine's
    # provider, not rolap-server's response.
    [switch]$NoAuth,
    [switch]$KeepOpen
)

$ErrorActionPreference = 'Stop'

if ($NoAuth) { $User = ''; $Password = '' }

function ReleaseCom([object]$value) {
    if ($null -ne $value -and $value -is [System.__ComObject]) {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($value)
    }
}

$before = @(Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)

$excel = New-Object -ComObject Excel.Application
$excel.Visible = $true
$excel.DisplayAlerts = $false
$workbook = $excel.Workbooks.Add()

$vba = @'
Public Function ProbeMsolap(url As String, usr As String, pwd As String, cat As String, mdx As String) As String
    Dim out As String
    out = ""

    ' 1. Bare class activation. Isolates the provider from OLE DB, ADO, HTTP
    '    and auth, so a failure here is not a connection problem.
    On Error Resume Next
    Dim p As Object
    Set p = Nothing
    Set p = CreateObject("MSOLAP")
    If Err.Number <> 0 Then
        out = out & "CreateObject(MSOLAP) FAILED num=" & CStr(Err.Number) & " desc=" & Err.Description & vbLf
        Err.Clear
    Else
        out = out & "CreateObject(MSOLAP) OK" & vbLf
        Set p = Nothing
    End If
    On Error GoTo 0

    ' 2. A real MDX query through ADO + MSOLAP, exactly as a PivotTable does.
    On Error Resume Next
    Dim conn As Object
    Set conn = CreateObject("ADODB.Connection")
    If Err.Number <> 0 Then
        out = out & "CreateObject(ADODB.Connection) FAILED num=" & CStr(Err.Number) & vbLf
        ProbeMsolap = out
        Exit Function
    End If
    Dim cs As String
    cs = "Provider=MSOLAP;Data Source=" & url & ";Catalog=" & cat & ";"
    If Len(usr) > 0 Then cs = cs & "User ID=" & usr & ";"
    If Len(pwd) > 0 Then cs = cs & "Password=" & pwd & ";"
    conn.Open cs
    If Err.Number <> 0 Then
        out = out & "Connection.Open FAILED num=" & CStr(Err.Number) & " desc=" & Err.Description & vbLf
        Err.Clear
        ProbeMsolap = out
        Exit Function
    End If
    out = out & "Connection.Open OK" & vbLf

    Dim rs As Object
    Set rs = conn.Execute(mdx)
    If Err.Number <> 0 Then
        out = out & "Execute FAILED num=" & CStr(Err.Number) & " desc=" & Err.Description & vbLf
        Err.Clear
        conn.Close
        ProbeMsolap = out
        Exit Function
    End If
    out = out & "Execute OK" & vbLf

    ' Read the cellset defensively: every step is checked on its own so a
    ' failure names the property that broke instead of silently truncating the
    ' report mid-statement.
    Dim nAxes As Long
    nAxes = rs.Axes.Count
    If Err.Number <> 0 Then
        out = out & "  Axes.Count FAILED num=" & CStr(Err.Number) & " desc=" & Err.Description & vbLf
        Err.Clear
    Else
        out = out & "  Axes.Count=" & CStr(nAxes) & vbLf
    End If

    Dim a As Long
    For a = 0 To nAxes - 1
        Dim nPos As Long
        nPos = rs.Axes(a).Positions.Count
        If Err.Number <> 0 Then
            out = out & "  Axes(" & CStr(a) & ").Positions.Count FAILED num=" & CStr(Err.Number) & " desc=" & Err.Description & vbLf
            Err.Clear
        Else
            out = out & "  Axes(" & CStr(a) & ") positions=" & CStr(nPos) & vbLf
            Dim k As Long
            For k = 0 To nPos - 1
                Dim cap As String
                cap = rs.Axes(a).Positions(k).Members(0).Caption
                If Err.Number <> 0 Then
                    out = out & "    pos(" & CStr(k) & ") caption FAILED num=" & CStr(Err.Number) & vbLf
                    Err.Clear
                    Exit For
                End If
                out = out & "    pos(" & CStr(k) & ")=" & cap & vbLf
            Next k
        End If
    Next a

    Dim sCell As String
    sCell = CStr(rs(0).FormattedValue)
    If Err.Number <> 0 Then
        out = out & "  cell(0) FAILED num=" & CStr(Err.Number) & " desc=" & Err.Description & vbLf
        Err.Clear
    Else
        out = out & "  cell(0)=" & sCell & vbLf
    End If

    rs.Close
    conn.Close
    On Error GoTo 0

    ProbeMsolap = out
End Function
'@

$module = $workbook.VBProject.VBComponents.Add(1)  # 1 = vbext_ct_StdModule
$module.Name = 'RolapProbe'
$module.CodeModule.AddFromString($vba)

Start-Sleep -Seconds 2

try {
    $result = $excel.Run('ProbeMsolap', $XmlaUrl, $User, $Password, $Catalog, $Mdx)
    Write-Host '--- ProbeMsolap ---'
    Write-Host $result
}
catch {
    Write-Host "ProbeMsolap threw: $($_.Exception.Message)"
}

if (-not $KeepOpen) {
    try { $workbook.Close($false) } catch { }
    ReleaseCom $workbook
    try { $excel.Quit() } catch { }
    ReleaseCom $excel
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
    Start-Sleep -Seconds 2
    Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
        Where-Object { $before -notcontains $_.Id } |
        Stop-Process -Force -ErrorAction SilentlyContinue
}
else {
    $proc = Get-Process -Name 'EXCEL' -ErrorAction SilentlyContinue |
        Where-Object { $before -notcontains $_.Id } |
        Select-Object -First 1
    if ($proc) { Write-Host "Excel left open: pid $($proc.Id)" }
}
