# Makes the package for the Microsoft Store from target/release/rustytex.exe and dist-tex/TinyTeX.
# The Store signs it. The names below are those of "Product identity" in Partner Center.
# Usage: pwsh packaging/msix/build.ps1 -Version 1.2.3
param([Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'
$name = 'mouradbenabdallah.rustyteX'
$publisher = 'CN=97CE100E-AB08-43F8-955F-E7190CEAC0B6'
# Must be the "publisher display name" of the account.
$publisherName = 'rustyteX'

$layout = 'msix-layout'
New-Item -ItemType Directory -Force "$layout/assets", "$layout/resources", 'store' | Out-Null
Copy-Item target/release/rustytex.exe, THIRD-PARTY-LICENSES.html $layout
Copy-Item LICENSE "$layout/LICENSE.txt"
Copy-Item -Recurse dist-tex/TinyTeX "$layout/resources/"

# The icons in the sizes that Windows asks for.
Add-Type -AssemblyName System.Drawing
$icon = [System.Drawing.Image]::FromFile((Resolve-Path packaging/rustytex.png))
foreach ($picture in @{ StoreLogo = 50; Square44x44Logo = 44; Square150x150Logo = 150 }.GetEnumerator()) {
    $small = [System.Drawing.Bitmap]::new($picture.Value, $picture.Value)
    $draw = [System.Drawing.Graphics]::FromImage($small)
    $draw.InterpolationMode = 'HighQualityBicubic'
    $draw.DrawImage($icon, 0, 0, $picture.Value, $picture.Value)
    $small.Save((Join-Path (Resolve-Path "$layout/assets") "$($picture.Key).png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $draw.Dispose(); $small.Dispose()
}
$icon.Dispose()

$manifest = Get-Content -Raw packaging/msix/AppxManifest.xml
$manifest = $manifest.Replace('__NAME__', $name).Replace('__PUBLISHER__', $publisher).Replace('__PUBLISHER_NAME__', $publisherName)
$manifest.Replace('__VERSION__', $Version) | Set-Content -Encoding utf8 "$layout/AppxManifest.xml"

$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}/Windows Kits/10/bin/10.*/x64/makeappx.exe" | Sort-Object FullName | Select-Object -Last 1
& $makeappx pack /o /d $layout /p "store/rustyteX-$Version-windows-x64.msix" | Select-Object -Last 3
if ($LASTEXITCODE -ne 0) { throw 'makeappx failed' }
