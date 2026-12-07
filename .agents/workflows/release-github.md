---
description: Bump version, build Windows .msi installer, and publish a new GitHub Release.
---

# Release CineVault to GitHub (MSI + Binary)

Bump the semantic version (or package the initial `0.1.0` release), verify tests and build outputs, push the release tag (`v<version>`), and publish the GitHub Release so CineVault's In-App Updater (`src/updater.rs`) picks it up automatically.

## STRICT SECURITY GUARDRAILS
Never stage, commit, or attach personal files or secrets:
- **Never commit:** `.env`, `*.env`, `*.db`, `*.db-wal`, `*.db-shm`, `cinevault_backup.json`, `cache/`, `.cache/`, `target/`, `release/`, `*.exe`, `*.msi`, `*.wixobj`, `*.wixpdb`, `project_source_bundle.md`
- **Never overwrite portable user files:** Keep `.\release\.env` and `.\release\cinevault.db` untouched when copying `.\target\release\cinevault.exe`.

## EXECUTION STEPS (RUN IN POWERSHELL FROM PROJECT ROOT)
1. **Determine the Target Semantic Version:**
   Check the current version in `Cargo.toml` and either confirm an initial release (e.g. `0.1.0`) or bump patch/minor/major (e.g. `0.1.1`, `0.2.0`):
   ```powershell
   Select-String -Path 'Cargo.toml' -Pattern '^version\s*='
   ```
   Ask the user if the desired `<version>` is not already specified.

2. **Update Version in `Cargo.toml` & `wix/main.wxs`:**
   Set `version = "<version>"` in `Cargo.toml` and `<?define Version = "<version>.0" ?>` in `wix/main.wxs` (keeping `UpgradeCode` unchanged so upgrades replace prior installs cleanly). Refresh `Cargo.lock` via `cargo check` if needed.

3. **Run Tests, Build Release Binary & Package `.msi`:**
   ```powershell
   cargo test --locked
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

   cargo build --release --locked
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

   $cargoToml = Get-Content 'Cargo.toml' -Raw
   $cargoToml -match '(?m)^version\s*=\s*"([^"]+)"' | Out-Null
   $ver = $Matches[1].Trim()

   Copy-Item -Path '.\target\release\cinevault.exe' -Destination '.\release\cinevault.exe' -Force
   New-Item -ItemType Directory -Force -Path '.\target\wix' | Out-Null
   wix build -arch x64 -ext WixToolset.UI.wixext -d "Version=$ver.0" -o ".\target\wix\CineVault-$ver-x64.msi" '.\wix\main.wxs'
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   Copy-Item -Path ".\target\wix\CineVault-$ver-x64.msi" -Destination ".\release\CineVault-$ver-x64.msi" -Force
   Get-Item ".\release\CineVault-$ver-x64.msi", ".\release\cinevault.exe" | Select-Object FullName, Length
   ```

4. **Security Audit, Commit & Push Tag:**
   Verify `.gitignore` keeps binaries/secrets excluded, stage changes, run the leak audit, commit, tag `v<version>`, and push `main` + tag to `origin`:
   ```powershell
   git rm --cached -rf --ignore-unmatch cache/ .cache/ tokens/ target/ release/ build/ dist/ .venv/ .gradle/ node_modules/ .idea/ 2>$null
   git rm --cached -f --ignore-unmatch .env cinevault.db cinevault.db-wal cinevault.db-shm cinevault_backup.json client_secrets.json credentials.json google-services.json auth_state.json project_source_bundle.md source_code.md 2>$null

   git add .gitignore Cargo.toml Cargo.lock wix/main.wxs
   git add -A

   $staged = @(git diff --cached --name-only)
   $blockedPaths = $staged | Select-String -Pattern '(^|/)\.env($|\.(?!example$))|\.env\.local$|\.db(-wal|-shm)?$|\.exe$|\.pdb$|\.msi$|\.wixobj$|\.wixpdb$|\.apk$|\.token$|\.jks$|\.keystore$|(^|/)cache/|(^|/)\.cache/|(^|/)tokens/|(^|/)target/|(^|/)release/|cinevault_backup\.json$|client_secrets.*\.json$|credentials\.json$|google-services\.json$|auth_state\.json$|project_source_bundle\.md$|source_code\.md$'
   if ($blockedPaths) {
       Write-Error "ABORTING: Excluded or sensitive files staged:`n$($blockedPaths -join "`n")"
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

   if ($staged.Count -gt 0) {
       git commit -m "chore(release): v$ver"
       if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   }

   git tag -a "v$ver" -m "CineVault v$ver"
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   git push origin main
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   git push origin "v$ver"
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   ```

5. **Publish GitHub Release (via `gh` CLI or GitHub Actions):**
   Check whether `gh` is authenticated; if so, publish immediately, otherwise let `.github/workflows/release.yml` build and publish the tag release on GitHub:
   ```powershell
   gh auth status 2>$null
   if ($LASTEXITCODE -eq 0) {
       gh release create "v$ver" ".\release\CineVault-$ver-x64.msi" ".\release\cinevault.exe" --title "CineVault v$ver" --generate-notes
   } else {
       Write-Host "Tag v$ver pushed. GitHub Actions (.github/workflows/release.yml) will build and publish the release assets automatically."
   }
   ```
