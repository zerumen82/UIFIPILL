$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$wdk  = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk\nuget\pkg\c'
$sdk  = 'C:\Program Files (x86)\Windows Kits\10'
$msvc = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.29.30133'
$ver  = '10.0.26100.0'

$cl   = "$msvc\bin\HostX64\x64\cl.exe"
$link = "$msvc\bin\HostX64\x64\link.exe"

$inc = @(
  "/I$wdk\Include\$ver\km",
  "/I$wdk\Include\$ver\km\crt",
  "/I$sdk\Include\$ver\shared",
  "/I$msvc\include"
)
$defs = @('/D_AMD64_', '/D_WIN64', '/DWIN32', '/D_WIN32_WINNT=0x0A00')

Push-Location $here
try {
  & $cl /nologo /c /W3 /WX- /kernel /Gy /Zi /O1 @defs @inc /Fo:rt3070raw.obj rt3070raw.c
  if ($LASTEXITCODE -ne 0) { throw "cl failed: $LASTEXITCODE" }
  & $link /nologo /SUBSYSTEM:NATIVE /DRIVER /ENTRY:DriverEntry /OUT:rt3070raw.sys /NODEFAULTLIB `
    "/LIBPATH:$wdk\Lib\$ver\km\x64" "/LIBPATH:$msvc\lib\x64" `
    rt3070raw.obj ntoskrnl.lib hal.lib wdm.lib usbd.lib bufferoverflowK.lib
  if ($LASTEXITCODE -ne 0) { throw "link failed: $LASTEXITCODE" }
  Get-Item rt3070raw.sys | Select-Object FullName,Length,LastWriteTime
} finally { Pop-Location }
