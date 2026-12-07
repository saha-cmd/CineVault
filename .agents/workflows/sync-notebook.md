---
description: Generate a clean, consolidated Markdown bundle of the CineVault codebase to sync with Gemini Notebook.
---

# Sync Project Source Bundle for Gemini Notebook

Collect all relevant Rust source code, Cargo manifests, documentation, and workflow definitions into a single UTF-8 Markdown file (`project_source_bundle.md`) in the project root, verify it contains zero secrets, and push it directly to Gemini Notebook (`Library for Movies/Series/Anime`) via the `notebooklm` MCP server.

## STRICT EXCLUSIONS (NEVER INCLUDE)
Do NOT read or include any of the following in the bundle:
- **Secrets & credentials:** `.env`, `*.env`, `*.env.local`, `client_secrets*`, `credentials.json`, `google-services.json`, `auth_state.json`, `tokens/`, `*.token`, `*.keystore`, `*.jks`
- **Personal database & backups:** `*.db`, `*.db-wal`, `*.db-shm`, `cinevault_backup.json` (never dump personal watchlist rows)
- **Version control & dependencies:** `.git/`, `node_modules/`, `.venv/`, `__pycache__/`, `.gradle/`, `.idea/`, `.vscode/`
- **Build artifacts & binaries:** `target/`, `release/`, `build/`, `dist/`, `out/`, `*.msi`, `*.apk`, `*.exe`, `*.pdb`, `*.jar`, `*.png`, `*.jpg`, `*.jpeg`, `*.ico`
- **Local runtime caches & prior bundles:** `cache/`, `.cache/`, `*cache*.json`, `*.log`, `source_code.md`, `project_source_bundle.md`

## EXECUTION STEPS
1. **Scan Project Tree:**
   Locate all clean source and configuration files in `CineVault-Rust` (`Cargo.toml`, `src/**/*.rs`, `README.md`, `.env.example`, `.gitignore`, and any `.agents/workflows/*.md` files).
2. **Generate `project_source_bundle.md`:**
   Run the following PowerShell script from the project root to write `project_source_bundle.md` (UTF-8 encoding) containing:
   - A header with the current generation timestamp and latest Git commit hash (`git rev-parse --short HEAD`).
   - A clean directory tree of included source files.
   - Each file's relative path as a `## File: <relative_path>` heading followed by its full contents inside a fenced code block matching its file extension (`rust`, `toml`, `markdown`, `dotenv`, etc.).

   ```powershell
   $root = (Get-Location).Path
   $outFile = Join-Path $root 'project_source_bundle.md'
   $commit = (git rev-parse --short HEAD 2>$null)
   if (-not $commit) { $commit = 'unknown' }
   $timestamp = Get-Date -Format 'yyyy-MM-dd HH:mm:ss zzz'

   $excludeDirRegex = '(^|[\\/])(\.git|target|release|build|dist|out|cache|\.cache|tokens|node_modules|\.venv|__pycache__|\.gradle|\.idea|\.vscode)([\\/]|$)'
   $excludeFileRegex = '(^\.env$|\.env$|\.env\.local$|\.db(-wal|-shm)?$|cinevault_backup\.json$|client_secrets|credentials\.json$|google-services\.json$|auth_state\.json$|\.token$|\.keystore$|\.jks$|cache.*\.json$|\.log$|^project_source_bundle\.md$|^source_code\.md$)'

   $candidates = @()
   foreach ($name in @('Cargo.toml', 'README.md', '.env.example', '.gitignore')) {
       $p = Join-Path $root $name
       if (Test-Path $p -PathType Leaf) { $candidates += Get-Item -Force $p }
   }
   if (Test-Path (Join-Path $root 'src')) {
       $candidates += Get-ChildItem -Path (Join-Path $root 'src') -Recurse -File -Filter '*.rs'
   }
   if (Test-Path (Join-Path $root '.agents\workflows')) {
       $candidates += Get-ChildItem -Path (Join-Path $root '.agents\workflows') -File -Filter '*.md'
   }

   $files = $candidates | Where-Object {
       $rel = $_.FullName.Substring($root.Length + 1) -replace '\\', '/'
       ($rel -notmatch $excludeDirRegex) -and ($_.Name -notmatch $excludeFileRegex)
   } | Sort-Object { $_.FullName.Substring($root.Length + 1) -replace '\\', '/' } -Unique

   $sb = [System.Text.StringBuilder]::new()
   [void]$sb.AppendLine('# CineVault-Rust Project Source Bundle')
   [void]$sb.AppendLine('')
   [void]$sb.AppendLine("- **Generated:** $timestamp")
   [void]$sb.AppendLine("- **Git Commit:** ``$commit``")
   [void]$sb.AppendLine("- **Bundled Files:** $($files.Count)")
   [void]$sb.AppendLine('')
   [void]$sb.AppendLine('## Directory Tree')
   [void]$sb.AppendLine('```text')
   foreach ($f in $files) {
       $rel = $f.FullName.Substring($root.Length + 1) -replace '\\', '/'
       [void]$sb.AppendLine($rel)
   }
   [void]$sb.AppendLine('```')
   [void]$sb.AppendLine('')

   foreach ($f in $files) {
       $rel = $f.FullName.Substring($root.Length + 1) -replace '\\', '/'
       $lang = switch -Regex ($f.Name) {
           '\.rs$'           { 'rust'; break }
           '\.toml$'         { 'toml'; break }
           '\.md$'           { 'markdown'; break }
           '^\.env\.example$'{ 'dotenv'; break }
           '^\.gitignore$'   { 'gitignore'; break }
           default           { 'text' }
       }
       [void]$sb.AppendLine("## File: $rel")
       [void]$sb.AppendLine('')
       [void]$sb.AppendLine(('````' + $lang))
       [void]$sb.AppendLine([System.IO.File]::ReadAllText($f.FullName).TrimEnd("`r", "`n"))
       [void]$sb.AppendLine('````')
       [void]$sb.AppendLine('')
   }

   [System.IO.File]::WriteAllText($outFile, $sb.ToString(), [System.Text.UTF8Encoding]::new($false))
   ```

3. **Verify Output:**
   Confirm `project_source_bundle.md` exists, is non-empty, and contains zero sensitive credentials (`TMDB_API_KEY=`, `OMDB_API_KEY=`, `GOCSPX-`, private keys, or `.env` values other than placeholder text in `.env.example`), then print the file count and size:
   ```powershell
   $bundle = Get-Item '.\project_source_bundle.md'
   $secretHits = Select-String -Path $bundle.FullName -CaseSensitive -Pattern '(^\s*(TMDB_API_KEY|OMDB_API_KEY)\s*=\s*(?!your_)[A-Za-z0-9_\-\.]{8,}|GOCSPX-[0-9A-Za-z\-_]{10,}|AIza[0-9A-Za-z\-_]{20,}|BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY)'
   if ($secretHits) {
       Remove-Item $bundle.FullName -Force
       Write-Error "ABORTED: Potential secret detected and bundle deleted:`n$($secretHits -join "`n")"
       exit 1
   }
   $fileCount = (Select-String -Path $bundle.FullName -Pattern '^## File: ').Count
   $sizeKb = [Math]::Round($bundle.Length / 1KB, 2)
   Write-Host "Verified project_source_bundle.md: $fileCount files, $sizeKb KB, zero secrets detected."
   ```

4. **Push Automatically via `notebooklm` MCP:**
   After the bundle passes the secret audit, sync it directly to the Gemini Notebook (`Library for Movies/Series/Anime`, UUID `12da0a18-659b-428a-ab27-b1a3cb517111`):
   - Call `notebook_get` (`notebook_id: "12da0a18-659b-428a-ab27-b1a3cb517111"`) to note any prior `project_source_bundle.md` source IDs (if that UUID is not found, locate `"Library for Movies/Series/Anime"` via `notebook_list`).
   - Upload the verified bundle using `source_add`:
     - `notebook_id`: `"12da0a18-659b-428a-ab27-b1a3cb517111"`
     - `source_type`: `"file"`
     - `file_path`: `"F:\\documents\\PROJ\\app\\CineVault-Rust\\project_source_bundle.md"`
     - `wait`: `true`, `wait_timeout`: `120`
   - Once `source_add` returns `status: "success"` and `ready: true`, remove any older `project_source_bundle.md` source IDs from that notebook using `source_delete` (`source_id` / `source_ids`, `confirm: true`)—never deleting any other sources—then verify with `notebook_get` that the new `source_id` is present and report the result.
   - If the `notebooklm` MCP server is unavailable or reports an auth error, report it clearly and instruct the user to run `nlm login` or upload `project_source_bundle.md` manually.
