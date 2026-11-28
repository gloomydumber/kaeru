# kaeru (https://github.com/gloomydumber/kaeru) keeps track of this tab, so
# that it can come back after the terminal closes. Your profile loads this
# with: Invoke-Expression (& kaeru init powershell | Out-String)

if ($Host.Name -eq 'ConsoleHost' -and -not [Console]::IsInputRedirected -and
    $null -eq $global:__kaeru_cwd_file) {
    $global:__kaeru_cwd_file = ''
    $__kaeru_ask = $false
    $__kaeru_encoding = [Console]::OutputEncoding
    try {
        # kaeru prints a path, which can hold any character, as UTF-8.
        [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
        $global:__kaeru_cwd_file = [string] (& kaeru shell start --pid $PID | Select-Object -Last 1)
        # Exit code 3: tabs are waiting, and this tab is the one that asks.
        $__kaeru_ask = $LASTEXITCODE -eq 3
    } catch {
    } finally {
        [Console]::OutputEncoding = $__kaeru_encoding
        Remove-Variable -Name __kaeru_encoding
    }
    if ($__kaeru_ask) {
        & kaeru
    }
    Remove-Variable -Name __kaeru_ask
    if ($global:__kaeru_cwd_file) {
        # The prompt writes the folder to the tab's .cwd file when it changes,
        # without starting a process.
        $global:__kaeru_last_cwd = ''
        $global:__kaeru_prompt = $function:prompt
        function global:prompt {
            try {
                $location = $ExecutionContext.SessionState.Path.CurrentLocation
                if ($location.Provider.Name -eq 'FileSystem' -and
                    $location.ProviderPath -ne $global:__kaeru_last_cwd) {
                    [System.IO.File]::WriteAllText($global:__kaeru_cwd_file, $location.ProviderPath)
                    $global:__kaeru_last_cwd = $location.ProviderPath
                }
            } catch {
            }
            & $global:__kaeru_prompt
        }
    }
}
