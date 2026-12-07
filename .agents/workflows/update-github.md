---
description: Audit secrets, test, build Windows .msi installer, push code changes, and publish a new GitHub Release in one command.
---

# Update GitHub & Publish Release (End-to-End)

Audit secrets, run unit tests, build the release binary and Windows `.msi` installer, commit and push clean source changes to `main` on GitHub (`https://github.com/saha-cmd/CineVault.git`), and tag + publish the GitHub Release in one command so CineVault's In-App Updater (`src/updater.rs`) picks it up automatically.

## STRICT SECURITY GUARDRAILS (CRITICAL)
Under NO circumstances must any of the following be tracked, staged, or pushed to GitHub:
- **Credentials & secrets:** `.env`, `*.env`, `*.env.local` (keep `!.env.example` tracked), `client_secrets.json`, `*client_secret*.json`, `credentials.json`, `google-services.json`, `auth_state.json`, `tokens/`, `*.token`, `*.jks`, `*.keystore`
- **Personal databases & backups:** `*.db`, `*.db-wal`, `*.db-shm`, `cinevault_backup.json`
- **Local caches, logs & bundles:** `cache/`, `.cache/`, `*cache*.json`, `*.log`, `crash.log`, `project_source_bundle.md`, `source_code.md`
- **Build artifacts & binaries:** `/target/`, `/release/`, `build/`, `.gradle/`, `node_modules/`, `out/`, `dist/`, `.venv/`, `.idea/`, `*.msi`, `*.wixobj`, `*.wixpdb`, `*.apk`, `*.exe`, `*.pdb`
- **Never overwrite portable user files:** Keep `.\release\.env` and `.\release\cinevault.db` untouched when copying `.\target\release\cinevault.exe`.

## EXECUTION STEPS (RUN IN POWERSHELL FROM PROJECT ROOT)

### 1. Determine & Bump Semantic Version (`Cargo.toml` & `wix/main.wxs`)
1. Read the current `version` from `Cargo.toml` (e.g. `0.1.0`):
   ```powershell
   $cargoToml = Get-Content 'Cargo.toml' -Raw
   if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
       Write-Error "ABORTING: Could not parse version from Cargo.toml."
       exit 1
   }
   $ver = $Matches[1].Trim()
   Write-Host "Current Cargo.toml version: $ver"
   ```
2. Check if tag or release `v<version>` already exists on GitHub (`git ls-remote --tags origin refs/tags/v<version>` or `gh release view v<version>`):
   ```powershell
   $remoteTag = git ls-remote --tags origin "refs/tags/v$ver"
   $releaseExists = $false
   if (Get-Command gh -ErrorAction SilentlyContinue) {
       gh release view "v$ver" 2>$null | Out-Null
       if ($LASTEXITCODE -eq 0) { $releaseExists = $true }
   }
   ```
   - If `v<version>` does **not** exist yet (e.g. initial `0.1.0` release), keep `<version>` as-is.
   - If `v<version>` already exists, increment the patch version (`X.Y.Z` -> `X.Y.(Z+1)`, or minor/major if requested by the user), update `version = "<new_version>"` in `Cargo.toml`, update `wix/main.wxs` if its version is hardcoded instead of using `$(var.Version)` (and keep its fallback `<?define Version = "<new_version>.0" ?>` in sync), and run `cargo check` so `Cargo.lock` stays updated:
     ```powershell
     if ($remoteTag -or $releaseExists) {
         $parts = $ver.Split('.')
         $ver = "$($parts[0]).$($parts[1]).$([int]$parts[2] + 1)"
         Write-Host "Tag/Release already exists on GitHub. Bumping version to: $ver"

         $cargoUpdated = $cargoToml -replace '(?m)^(version\s*=\s*)"[^"]+"', "`$1`"$ver`""
         Set-Content -Path 'Cargo.toml' -Value $cargoUpdated -NoNewline

         $wxs = Get-Content 'wix\main.wxs' -Raw
         $wxsUpdated = $wxs -replace '(<\?define\s+Version\s*=\s*)"[^"]+"(\s*\?>)', "`$1`"$ver.0`"`$2"
         if ($wxsUpdated -notmatch 'Version="\$\(var\.Version\)"') {
             $wxsUpdated = $wxsUpdated -replace '(Version=)"[^"]+"', "`$1`"$ver.0`""
         }
         Set-Content -Path 'wix\main.wxs' -Value $wxsUpdated -NoNewline

         cargo check
         if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
     } else {
         Write-Host "Version v$ver does not exist on GitHub yet. Keeping $ver."
     }
     ```

### 2. Test, Build Release Binary & Package `.msi` Installer
Run unit tests first and abort immediately on any failure, then build the optimized release binary, copy `target\release\cinevault.exe` to `.\release\cinevault.exe` (without overwriting `.\release\.env` or `.\release\cinevault.db`), and package `.\release\CineVault-<version>-x64.msi` via WiX (`wix build` or `cargo wix --no-build`):
```powershell
cargo test
if ($LASTEXITCODE -ne 0) {
    Write-Error "ABORTING: cargo test failed."
    exit $LASTEXITCODE
}

cargo build --release
if ($LASTEXITCODE -ne 0) {
    Write-Error "ABORTING: cargo build --release failed."
    exit $LASTEXITCODE
}

New-Item -ItemType Directory -Force -Path '.\release', '.\target\wix' | Out-Null
Copy-Item -Path '.\target\release\cinevault.exe' -Destination '.\release\cinevault.exe' -Force

$wixExe = (Get-Command wix -ErrorAction SilentlyContinue).Source
if (-not $wixExe) {
    $wixExe = Get-ChildItem 'C:\Program Files\WiX Toolset v*\bin\wix.exe', "$env:USERPROFILE\.dotnet\tools\wix.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if ($wixExe) {
    & $wixExe build -arch x64 -ext WixToolset.UI.wixext -d "Version=$ver.0" -o ".\target\wix\CineVault-$ver-x64.msi" '.\wix\main.wxs'
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Copy-Item -Path ".\target\wix\CineVault-$ver-x64.msi" -Destination ".\release\CineVault-$ver-x64.msi" -Force
} else {
    cargo wix --no-build -o ".\release\CineVault-$ver-x64.msi"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Get-Item ".\release\CineVault-$ver-x64.msi", ".\release\cinevault.exe" | Select-Object FullName, Length
```

### 3. Security Leak Audit, Commit & Push Source Changes to `main`
1. **Verify `.gitignore` Coverage:**
   Confirm `.gitignore` excludes `.env`, `*.env`, `*.env.local` (while keeping `!.env.example` tracked), `*.db`, `*.db-wal`, `*.db-shm`, `cinevault_backup.json`, `cache/`, `.cache/`, `*cache*.json`, `*.log`, `crash.log`, `project_source_bundle.md`, `source_code.md`, `/target/`, `/release/`, `*.msi`, `*.wixobj`, `*.wixpdb`, and `*.exe`.
2. **Untrack Accidentally Tracked Sensitive/Build Files (Preserves Local Files) & Stage Clean Files:**
   ```powershell
   git rm --cached -rf --ignore-unmatch cache/ .cache/ tokens/ target/ release/ build/ dist/ .venv/ .gradle/ node_modules/ .idea/ 2>$null
   git rm --cached -f --ignore-unmatch .env cinevault.db cinevault.db-wal cinevault.db-shm cinevault_backup.json client_secrets.json credentials.json google-services.json auth_state.json project_source_bundle.md source_code.md 2>$null

   git add .gitignore
   git add -A
   git status --short
   ```
3. **Run Pre-Commit Leak & Artifact Audit (Abort Immediately on Any Hit):**
   Check `git diff --cached --name-only` and staged file contents before committing:
   ```powershell
   $staged = @(git diff --cached --name-only)
   if ($staged.Count -gt 0) {
       $blockedPaths = $staged | Select-String -Pattern '(^|/)\.env($|\.(?!example$))|\.env\.local$|secret|credentials|token|auth_state|(^|/)cache/|(^|/)\.cache/|project_source_bundle\.md$|source_code\.md$|\.db(-wal|-shm)?$|\.msi$|\.wixobj$|\.wixpdb$|\.exe$|\.pdb$|\.keystore$|\.jks$|(^|/)target/|(^|/)release/|cinevault_backup\.json$|google-services\.json$'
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
   } else {
       Write-Host "No staged changes to commit."
   }
   ```
4. **Commit & Push to `origin main`:**
   If `$staged.Count -gt 0`, inspect `git diff --cached --stat`, craft a concise Conventional Commit message summarizing the code updates and version bump (`feat:`, `fix:`, `chore:`, `docs:`, `build:`, `refactor:`), commit, and push to `origin main`:
   ```powershell
   if ($staged.Count -gt 0) {
       git diff --cached --stat
       git commit -m "<type>(<scope>): <concise summary of changes and v$ver>"
       if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   }
   git push -u origin main
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   ```

### 4. Tag & Publish the `.msi` GitHub Release
Create or update the Git tag `v<version>`, push it, and publish (or update) the GitHub Release via `gh`:
```powershell
git tag -f "v$ver"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
git push -f origin "v$ver"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if (Get-Command gh -ErrorAction SilentlyContinue) {
    gh auth status 2>$null
    if ($LASTEXITCODE -eq 0) {
        gh release view "v$ver" 2>$null | Out-Null
        if ($LASTEXITCODE -ne 0) {
            gh release create "v$ver" ".\release\CineVault-$ver-x64.msi" ".\release\cinevault.exe" --title "CineVault v$ver" --generate-notes --verify-tag
        } else {
            gh release upload "v$ver" ".\release\CineVault-$ver-x64.msi" ".\release\cinevault.exe" --clobber
        }
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } else {
        Write-Warning "GitHub CLI is not authenticated. Run 'gh auth login' to publish the release locally, or trigger '.github/workflows/release.yml' via workflow_dispatch on GitHub Actions."
    }
} else {
    Write-Warning "GitHub CLI ('gh') is not installed. Install it and run 'gh auth login', or trigger '.github/workflows/release.yml' via workflow_dispatch on GitHub Actions."
}
```
