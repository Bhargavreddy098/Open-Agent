param(
  [Parameter(Mandatory = $true)]
  [string]$LeasePath
)

$ErrorActionPreference = "Stop"

$dir = [System.IO.Path]::GetDirectoryName($LeasePath)
if (-not [string]::IsNullOrEmpty($dir) -and -not (Test-Path -LiteralPath $dir)) {
  [System.IO.Directory]::CreateDirectory($dir) | Out-Null
}

$stream = $null
try {
  $stream = [System.IO.File]::Open(
    $LeasePath,
    [System.IO.FileMode]::OpenOrCreate,
    [System.IO.FileAccess]::ReadWrite,
    [System.IO.FileShare]::None
  )
  $proc = [System.Diagnostics.Process]::GetCurrentProcess()
  $ready = @{
    ready = $true
    pid = $proc.Id
    birthTime = $proc.StartTime.ToUniversalTime().ToString("o")
  } | ConvertTo-Json -Compress
  [Console]::Out.WriteLine($ready)
  [Console]::Out.Flush()

  # Hold the exclusive handle until the parent closes the control pipe (EOF)
  while ($null -ne [Console]::In.ReadLine()) {
  }
} catch {
  [Console]::Error.WriteLine("LEASE_BUSY")
  exit 2
} finally {
  if ($null -ne $stream) {
    $stream.Dispose()
  }
}
