# Run only the installer's PATH branch against an in-memory user environment.
# The actual download, checksum and startup checks are in install.mjs.
$ErrorActionPreference = 'Stop'
$source = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../../install/install.ps1') -Raw
$offset = $source.IndexOf('if (-not $hasExistingOther) {', [StringComparison]::Ordinal)
if ($offset -lt 0) { throw 'Cannot find the PATH update in install.ps1' }
$update = [ScriptBlock]::Create($source.Substring($offset))

function Get-Env {
  param([String]$Key)
  if ($Key -ne 'Path') { throw "Unexpected environment read of $Key" }
  return $initial
}
function Write-Env {
  param([String]$Key, [String]$Value)
  if ($Key -ne 'Path') { throw "Unexpected environment write of $Key" }
  $script:written = $Value
}

$installDir = 'C:\Test User\.opentp\bin'
$cases = @(
  @{ Old = ''; Next = $installDir },
  @{ Old = 'C:\Tools'; Next = "C:\Tools;$installDir" },
  @{ Old = ';C:\Tools;; '; Next = "C:\Tools;$installDir" },
  @{ Old = '%HOME%\Scripts;D:\Tools'; Next = "%HOME%\Scripts;D:\Tools;$installDir" },
  @{ Old = "C:\Tools;$installDir"; Next = $null },
  @{ Old = $installDir.ToUpperInvariant(); Next = $null },
  @{ Old = 'C:\Tools'; Other = $true; Next = $null }
)
$original = $env:PATH
try {
  foreach ($test in $cases) {
    $initial = $test.Old
    $hasExistingOther = [bool]$test.Other
    $script:written = $null
    $env:PATH = $original
    & $update | Out-Null
    if ($script:written -cne $test.Next) {
      throw "Expected path '$($test.Next)' from '$initial', got '$script:written'"
    }
    $expected = if ($null -eq $test.Next) { $original } else { "$original;$installDir" }
    if ($env:PATH -cne $expected) { throw 'Unexpected process PATH' }
  }
} finally {
  $env:PATH = $original
}
Write-Output "Verified $($cases.Count) Windows PATH cases"
