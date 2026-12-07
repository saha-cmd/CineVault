---
description: Safely sanitize, audit for secrets, commit, and push CineVault updates to GitHub main without publishing a release.
---

# Update GitHub Repository (Code Sync Only)

Safely sanitize, stage, commit, and push all current CineVault source code changes to the `main` branch on GitHub (`https://github.com/saha-cmd/CineVault.git`) without creating tags or publishing GitHub Releases.

## STRICT SECURITY GUARDRAILS (CRITICAL)
Under NO circumstances must any of the following be tracked, staged, or pushed to GitHub:
- **Credentials & secrets:** `.env`, `*.env`, `*.env.local`, `client_secrets.json`, `*client_secret*.json`, `credentials.json`, `google-services.json`, `auth_state.json`, `tokens/`, `*.token`, `*.jks`, `*.keystore`
- **Personal databases & backups:** `*.db`, `*.db-wal`, `*.db-shm`, `cinevault_backup.json`
- **Local caches & bundles:** `cache/`, `.cache/`, `*cache*.json`, `*.log`, `project_source_bundle.md`, `source_code.md`
- **Build artifacts & binaries:** `target/`, `release/`, `build/`, `.gradle/`, `node_modules/`, `out/`, `dist/`, `.venv/`, `.idea/`, `*.msi`, `*.apk`, `*.exe`, `*.pdb`

## EXECUTION STEPS (RUN IN POWERSHELL FROM PROJECT ROOT)
1. **Verify `.gitignore` Coverage:**
   Confirm `.gitignore` excludes all credential, SQLite database, cache, bundle, and build output patterns listed above while keeping `.env.example` tracked (`!.env.example`).
2. **Untrack Any Accidentally Cached Sensitive Files (Preserves Local Files):**
   ```powershell
   git rm --cached -rf --ignore-unmatch cache/ .cache/ tokens/ target/ release/ build/ dist/ .venv/ .gradle/ node_modules/ .idea/ 2>$null
   git rm --cached -f --ignore-unmatch .env cinevault.db cinevault.db-wal cinevault.db-shm cinevault_backup.json client_secrets.json credentials.json google-services.json auth_state.json project_source_bundle.md source_code.md 2>$null
   ```
3. **Stage Clean Source Files:**
   ```powershell
   git add .gitignore
   git add -A
   git status --short
   ```
4. **Run Pre-Commit Leak & Artifact Audit (Abort on Any Hit):**
   Check staged filenames and file contents before committing:
   ```powershell
   $staged = @(git diff --cached --name-only)
   if (-not $staged -or $staged.Count -eq 0) {
       Write-Host "No staged changes to commit."
       exit 0
   }

   $blockedPaths = $staged | Select-String -Pattern '(^|/)\.env($|\.(?!example$))|\.env\.local$|\.db(-wal|-shm)?$|\.exe$|\.pdb$|\.msi$|\.apk$|\.token$|\.jks$|\.keystore$|(^|/)cache/|(^|/)\.cache/|(^|/)tokens/|(^|/)target/|(^|/)release/|cinevault_backup\.json$|client_secrets.*\.json$|credentials\.json$|google-services\.json$|auth_state\.json$|project_source_bundle\.md$|source_code\.md$'
   if ($blockedPaths) {
       Write-Error "ABORTING: Sensitive or excluded files are staged:`n$($blockedPaths -join "`n")"
       exit 1
   }

   $secretPattern = '(^\s*(TMDB_API_KEY|OMDB_API_KEY)\s*=\s*(?!your_)[A-Za-z0-9_\-\.]{8,}|GOCSPX-[0-9A-Za-z\-_]{10,}|AIza[0-9A-Za-z\-_]{20,}|BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY)'
   $filesToScan = $staged | Where-Object { $_ -notmatch '^\.agents/workflows/.*\.md$' -and (Test-Path $_ -PathType Leaf) }
   if ($filesToScan) {
       $leaks = $filesToScan | Select-String -CaseSensitive -Pattern $secretPattern
       if ($leaks) {
           Write-Error "ABORTING: Potential secret detected in staged files:`n$($leaks -join "`n")"
           exit 1
       }
   }
   Write-Host "Audit passed: $($staged.Count) staged file(s) clean."
   ```
5. **Commit with a Conventional Commit Message:**
   Inspect `git diff --cached --stat` and craft a clear Conventional Commit summary (`feat:`, `fix:`, `docs:`, `chore:`, `build:`, `refactor:`):
   ```powershell
   git diff --cached --stat
   git commit -m "<type>(<scope>): <concise summary>"
   ```
6. **Push to `origin main` (No Tags / No GitHub Release):**
   Confirm remote points to `https://github.com/saha-cmd/CineVault.git` and push `main`:
   ```powershell
   git remote -v
   git push origin main
   ```
   Do **not** create or push tags (`git tag` / `git push --tags`) and do **not** run `gh release create`.
