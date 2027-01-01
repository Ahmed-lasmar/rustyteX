# Installs the Store package on a test computer, and checks that the app in it makes a PDF.
# It is signed with a certificate made here, which only this computer trusts. Needs an administrator.
$ErrorActionPreference = 'Stop'
$publisher = ([xml](Get-Content -Raw msix-layout/AppxManifest.xml)).Package.Identity.Publisher
$work = 'C:\msixtest'
New-Item -ItemType Directory -Force $work | Out-Null
Copy-Item store/*.msix "$work\test.msix"

$cert = New-SelfSignedCertificate -Type Custom -Subject $publisher -KeyUsage DigitalSignature -CertStoreLocation Cert:\CurrentUser\My `
    -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
Export-Certificate -Cert $cert -FilePath "$work\test.cer" | Out-Null
Import-Certificate -FilePath "$work\test.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}/Windows Kits/10/bin/10.*/x64/signtool.exe" | Sort-Object FullName | Select-Object -Last 1
& $signtool sign /fd SHA256 /sha1 $cert.Thumbprint "$work\test.msix"
if ($LASTEXITCODE -ne 0) { throw 'signtool failed' }

Add-AppxPackage "$work\test.msix"
$package = Get-AppxPackage | Where-Object { $_.Publisher -eq $publisher } | Select-Object -First 1
if (-not $package) { throw 'The package is not installed' }
Write-Host "Installed in $($package.InstallLocation)"

# The app cannot open a window here, as there is no graphics driver. This says so, for the record.
$app = Start-Process msix-layout\rustytex.exe -PassThru -RedirectStandardError "$work\window.txt"
Start-Sleep 20
Write-Host "::notice::Outside the package the app says: $((Get-Content "$work\window.txt" -ErrorAction SilentlyContinue) -join ' | ')"
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue

# So the app's own tests of compiling and of installing a LaTeX package run inside the package, where
# TeX is in a folder that nobody can write to.
Copy-Item (Get-Item tests/rustytex-*.exe | Select-Object -First 1) "$work\check.exe"
$texbin = Join-Path $package.InstallLocation 'resources\TinyTeX\bin\windows'
$failed = $false
foreach ($run in @{ name = 'compile'; args = 'compile::tests::documents compile::tests::drafts --test-threads=2' },
                 @{ name = 'packages'; args = 'packages:: --ignored --test-threads=1' }) {
    $out = "$work\$($run.name).txt"
    "cd /d $((Get-Location).Path)`r`nset TEXBIN=$texbin`r`n$work\check.exe $($run.args) > $out 2>&1`r`necho done %errorlevel% >> $out" | Set-Content "$work\$($run.name).cmd"
    # Without -PreventBreakaway, programs started from here would not belong to the package, as the app's do.
    Invoke-CommandInDesktopPackage -PackageFamilyName $package.PackageFamilyName -AppId App -PreventBreakaway -Command cmd.exe -Args "/c $work\$($run.name).cmd"
    foreach ($i in 1..120) { Start-Sleep 5; if ((Test-Path $out) -and (Select-String -Quiet '^done ' $out)) { break } }
    $said = Get-Content $out -ErrorAction SilentlyContinue
    if ($said -match '^done 0') {
        Write-Host "::notice::In the package, $($run.name): $(($said -match '^test result') -join ' ')"
    } elseif ($run.name -eq 'packages' -and -not ($said -match '^done ')) {
        # It downloads from a server on the internet, and a slow one is no mistake in the app.
        Write-Host "::warning::In the package, installing a LaTeX package did not finish in time."
    } else {
        $failed = $true
        $why = $said -match 'panicked|FAILED|denied|^done|^test result|Error'
        if (-not $why) { $why = $said }
        Write-Host "::error::In the package, $($run.name) failed: $((@($why) | Select-Object -First 30) -join ' | ')"
    }
}
Remove-AppxPackage $package.PackageFullName
if ($failed) { exit 1 }
