# Pester 5 tests of install.ps1's helpers. Run: Invoke-Pester scripts/install.Tests.ps1
# Each helper is loaded from install.ps1 by its AST, so the script's main part never runs.

BeforeAll {
    $script:Path = Join-Path $PSScriptRoot '../install.ps1'
    $ast = [Management.Automation.Language.Parser]::ParseFile($script:Path, [ref]$null, [ref]$null)
    $names = 'Get-ReleaseFromLocation', 'Get-ChecksumFor', 'Get-ForwardedArguments', 'Get-UninstallCommand',
        'Test-Archive', 'Test-Checkout', 'Get-ProgramFolders', 'Find-Release', 'Join-Arguments', 'Resolve-InstallFolder',
        'Test-SameFolder', 'Uninstall-Files', 'Get-KoopaGitFiles', 'Invoke-Uninstall'
    foreach ($fn in $ast.FindAll({ $args[0] -is [Management.Automation.Language.FunctionDefinitionAst] }, $false)) {
        if ($names -contains $fn.Name) { . ([scriptblock]::Create($fn.Extent.Text)) }
    }
}

Describe 'Get-ReleaseFromLocation' {
    It 'reads the version from a tag URL' { Get-ReleaseFromLocation 'https://github.com/ClaveConsulting/koopagit/releases/tag/v0.2.0' | Should -Be '0.2.0' }
    It 'keeps a pre-release suffix' { Get-ReleaseFromLocation 'https://github.com/ClaveConsulting/koopagit/releases/tag/v0.2.0-rc.1' | Should -Be '0.2.0-rc.1' }
    It 'gives nothing for the releases page (no release yet)' { Get-ReleaseFromLocation 'https://github.com/ClaveConsulting/koopagit/releases' | Should -BeNullOrEmpty }
    It 'gives nothing for no header' { Get-ReleaseFromLocation $null | Should -BeNullOrEmpty; Get-ReleaseFromLocation '' | Should -BeNullOrEmpty }
    It 'gives nothing for a bare v' { Get-ReleaseFromLocation 'https://github.com/x/releases/tag/v' | Should -BeNullOrEmpty }
}

Describe 'Get-ChecksumFor' {
    BeforeAll { $script:Sums = @('aaaa  koopagit-0.2.0-linux-x86_64.tar.gz', 'BBBB  koopagit-0.2.0-windows-x64.zip', 'cccc *koopagit-0.2.0-macos-arm64.tar.gz') }
    It 'finds the line of the file, lower-cased' { Get-ChecksumFor $script:Sums 'koopagit-0.2.0-windows-x64.zip' | Should -Be 'bbbb' }
    It 'accepts the binary-mode star' { Get-ChecksumFor $script:Sums 'koopagit-0.2.0-macos-arm64.tar.gz' | Should -Be 'cccc' }
    It 'gives nothing for a missing file' { Get-ChecksumFor $script:Sums 'koopagit-0.2.0-windows-arm64.zip' | Should -BeNullOrEmpty }
    It 'does not match a longer name' { Get-ChecksumFor @('dddd  koopagit-0.2.0-windows-x64.zip.old') 'koopagit-0.2.0-windows-x64.zip' | Should -BeNullOrEmpty }
}

Describe 'Get-ForwardedArguments' {
    It 'passes set switches and string values, in a stable order' {
        Get-ForwardedArguments @{ Yes = [switch]$true; Dest = 'C:\Program Files\K'; Explorer = [switch]$false } | Should -Be @('-Dest', 'C:\Program Files\K', '-Yes')
    }
    It 'gives nothing for no arguments' { @(Get-ForwardedArguments @{}).Count | Should -Be 0 }
    It 'leaves out -PauseAtEnd, which the run that downloads handles itself' {
        Get-ForwardedArguments @{ PauseAtEnd = [switch]$true; Yes = [switch]$true } | Should -Be @('-Yes')
    }
    It 'gives nothing when only -PauseAtEnd is set' {
        @(Get-ForwardedArguments @{ PauseAtEnd = [switch]$true }).Count | Should -Be 0
    }
}

Describe 'Get-UninstallCommand' {
    BeforeAll { $script:SystemRoot = $env:SystemRoot; $env:SystemRoot = 'C:\Windows' }
    AfterAll { $env:SystemRoot = $script:SystemRoot }
    It 'runs the installed installer with -PauseAtEnd' {
        Get-UninstallCommand 'C:\Users\me\AppData\Local\Programs\KoopaGit' |
            Should -Be '"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "C:\Users\me\AppData\Local\Programs\KoopaGit\install.ps1" -Uninstall -Dest "C:\Users\me\AppData\Local\Programs\KoopaGit" -PauseAtEnd'
    }
    It 'uses -Yes instead when quiet' {
        Get-UninstallCommand 'C:\K' -Quiet | Should -Be '"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "C:\K\install.ps1" -Uninstall -Dest "C:\K" -Yes'
    }
    It 'matches the smoke job''s parse' { (Get-UninstallCommand 'C:\K' -Quiet) -match '^"([^"]+)"\s+(.*)$' | Should -BeTrue }
}

Describe 'Test-Archive and Get-ProgramFolders' {
    BeforeEach { $script:D = Join-Path ([IO.Path]::GetTempPath()) ('kgtest-' + [guid]::NewGuid()); New-Item -ItemType Directory $script:D | Out-Null }
    AfterEach { Remove-Item -Recurse -Force $script:D }
    It 'is an archive with VERSION and koopagit-proc.exe' {
        Set-Content (Join-Path $script:D 'VERSION') '0.2.0'; Set-Content (Join-Path $script:D 'koopagit-proc.exe') ''
        Test-Archive $script:D | Should -BeTrue
    }
    It 'is not an archive without VERSION' { Set-Content (Join-Path $script:D 'koopagit-proc.exe') ''; Test-Archive $script:D | Should -BeFalse }
    It 'is not an archive for no folder' { Test-Archive '' | Should -BeFalse }
    It 'takes the programs and icons from an archive folder' {
        $f = Get-ProgramFolders $script:D
        $f.Bin | Should -Be $script:D; $f.Icons | Should -Be (Join-Path $script:D 'icons')
    }
    It 'takes them from target\release and the crate in a checkout' {
        Set-Content (Join-Path $script:D 'Cargo.toml') ''; New-Item -ItemType Directory (Join-Path $script:D 'crates/koopagit-proc') | Out-Null
        $f = Get-ProgramFolders $script:D
        $f.Bin | Should -Be (Join-Path $script:D 'target\release'); $f.Icons | Should -Be (Join-Path $script:D 'crates\koopagit-explorer\icons')
    }
}

Describe 'Find-Release' {
    AfterEach { Remove-Item Env:KOOPAGIT_VERSION -ErrorAction SilentlyContinue }
    It 'takes KOOPAGIT_VERSION without asking GitHub' { $env:KOOPAGIT_VERSION = '0.3.0-rc.1'; $script:ReleasesUrl = 'https://invalid.invalid/releases'; Find-Release | Should -Be '0.3.0-rc.1' }
    It 'gives nothing when the request fails' { $script:ReleasesUrl = 'https://invalid.invalid/releases'; Find-Release | Should -BeNullOrEmpty }
}

Describe 'Join-Arguments' {
    It 'keeps a trailing backslash inside quotes' { Join-Arguments @('-Dest', 'D:\A B\') | Should -Be '-Dest "D:\A B\\"' }
    It 'leaves plain arguments alone and escapes quotes' { Join-Arguments @('-Yes', 'C:\x', 'a "b"') | Should -Be '-Yes C:\x "a \"b\""' }
}

Describe 'Resolve-InstallFolder and Test-SameFolder' {
    It 'drops a trailing separator' -Skip:([IO.Path]::DirectorySeparatorChar -ne '\') { Resolve-InstallFolder 'D:\Apps\KoopaGit\' | Should -Be 'D:\Apps\KoopaGit' }
    It 'keeps the root of a drive' -Skip:([IO.Path]::DirectorySeparatorChar -ne '\') { Resolve-InstallFolder 'D:\' | Should -Be 'D:\' }
    It 'makes a relative folder absolute' { Resolve-InstallFolder 'kg' | Should -Be (Join-Path ([IO.Directory]::GetCurrentDirectory()) 'kg') }
    It 'compares folders ignoring case and a trailing backslash' {
        Test-SameFolder 'C:\Apps\KoopaGit\' 'c:\apps\koopagit' | Should -BeTrue
        Test-SameFolder 'C:\Apps\KoopaGit' 'C:\Apps\KoopaGit2' | Should -BeFalse
        Test-SameFolder '' 'C:\Apps' | Should -BeFalse
    }
}

Describe 'Uninstall-Files' {
    BeforeAll {
        $script:Binaries = 'koopagit-proc.exe', 'koopagit-merge.exe', 'koopagit-askpass.exe', 'koopagit_explorer.dll'
        $script:OverlayIcons = 'Modified', 'Normal'
        function Unregister-Explorer { $false }
        function Restart-Explorer { }
        function Unregister-Installation($scope, $dest) { $script:Unregistered += "$scope$dest" }
        function Ok($m) { $null = $m }
        function Warn($m) { $null = $m }
        function Info($m) { $null = $m }
    }
    BeforeEach {
        $script:Unregistered = @()
        $script:D = Join-Path ([IO.Path]::GetTempPath()) ('kgun-' + [guid]::NewGuid())
        New-Item -ItemType Directory (Join-Path $script:D 'icons') | Out-Null
        foreach ($f in $script:Binaries + 'koopagit.cmd', 'install.ps1', 'icons/ModifiedIcon.ico') { Set-Content (Join-Path $script:D $f) 'x' }
    }
    AfterEach { if (Test-Path $script:D) { Remove-Item -Recurse -Force $script:D } }
    It 'removes everything, then the machine entry, when nothing is locked' {
        Uninstall-Files $script:D
        Test-Path $script:D | Should -BeFalse
        $script:Unregistered | Should -Be @("machine$($script:D)")
    }
    It 'keeps the installer and the entry when a program cannot be removed' {
        # A default mock that calls the real cmdlet (a module-qualified name is mocked too), then a filtered one.
        $script:RealRemoveItem = Get-Command Remove-Item -CommandType Cmdlet
        Mock Remove-Item { & $script:RealRemoveItem @PesterBoundParameters }
        Mock Remove-Item -ParameterFilter { "$LiteralPath" -like '*koopagit-proc.exe' } { throw 'in use' }
        Mock Rename-Item { throw 'in use' }
        Uninstall-Files $script:D
        Test-Path (Join-Path $script:D 'install.ps1') | Should -BeTrue
        Test-Path (Join-Path $script:D 'koopagit-merge.exe') | Should -BeFalse
        $script:Unregistered | Should -BeNullOrEmpty
    }
}
