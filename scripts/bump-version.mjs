import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const ROOT = path.resolve(__dirname, '..')

const SEMVER_RE = /^(\d+)\.(\d+)\.(\d+)$/

function readFile(relPath) {
  return fs.readFileSync(path.join(ROOT, relPath), 'utf8')
}

function writeFileIfChanged(relPath, nextContent) {
  const fullPath = path.join(ROOT, relPath)
  const prevContent = fs.readFileSync(fullPath, 'utf8')
  if (prevContent === nextContent) {
    return false
  }
  fs.writeFileSync(fullPath, nextContent, 'utf8')
  return true
}

function parseSemver(ver) {
  const m = SEMVER_RE.exec(String(ver).trim())
  if (!m) {
    throw new Error(`非法语义化版本号: "${ver}"（应为 X.Y.Z 格式）`)
  }
  return [Number(m[1]), Number(m[2]), Number(m[3])]
}

function computeNextVersion(current, arg) {
  const [major, minor, patch] = parseSemver(current)
  if (!arg || arg === 'sync' || arg === '--sync') {
    return current
  }
  if (arg === 'patch') return `${major}.${minor}.${patch + 1}`
  if (arg === 'minor') return `${major}.${minor + 1}.0`
  if (arg === 'major') return `${major + 1}.0.0`
  parseSemver(arg)
  return arg
}

function updateJsonVersion(content, nextVersion) {
  const replaced = content.replace(
    /("version"\s*:\s*")([^"]+)(")/,
    `$1${nextVersion}$3`,
  )
  return replaced
}

function updatePackageLock(content, nextVersion) {
  // 仅更新顶层 version 和 packages[""].version
  let count = 0
  return content.replace(
    /("version"\s*:\s*")([^"]+)(")/g,
    (match, p1, _v, p3) => {
      count += 1
      if (count <= 2) {
        return `${p1}${nextVersion}${p3}`
      }
      return match
    },
  )
}

function updateCargoToml(content, nextVersion) {
  // 仅更新 [package] 段内的 version = "..."
  return content.replace(
    /(\[package\][\s\S]*?^version\s*=\s*")([^"]+)(")/m,
    `$1${nextVersion}$3`,
  )
}

function updateReadme(content, nextVersion) {
  let out = content.replace(
    /(img\.shields\.io\/badge\/Version-v)(\d+\.\d+\.\d+)/g,
    `$1${nextVersion}`,
  )
  out = out.replace(
    /(Token Usage Tracker_)(\d+\.\d+\.\d+)(_x64-setup\.exe)/g,
    `$1${nextVersion}$3`,
  )
  return out
}

function main() {
  const arg = process.argv[2] || 'sync'
  const pkgRaw = readFile('package.json')
  const pkg = JSON.parse(pkgRaw)
  const currentVersion = pkg.version
  const nextVersion = computeNextVersion(currentVersion, arg)

  const targets = [
    { file: 'package.json', transform: updateJsonVersion },
    { file: 'package-lock.json', transform: updatePackageLock, optional: true },
    { file: 'src-tauri/Cargo.toml', transform: updateCargoToml },
    { file: 'src-tauri/tauri.conf.json', transform: updateJsonVersion },
    { file: 'README.md', transform: updateReadme, optional: true },
  ]

  const changed = []
  for (const t of targets) {
    const fullPath = path.join(ROOT, t.file)
    if (t.optional && !fs.existsSync(fullPath)) continue
    const raw = readFile(t.file)
    const next = t.transform(raw, nextVersion)
    if (writeFileIfChanged(t.file, next)) {
      changed.push(t.file)
    }
  }

  if (arg === 'sync' || arg === '--sync') {
    if (changed.length === 0) {
      console.log(`[version] 已全部对齐到 v${nextVersion}`)
    } else {
      console.log(`[version] 已同步 v${nextVersion} 到: ${changed.join(', ')}`)
    }
  } else {
    console.log(
      `[version] v${currentVersion} -> v${nextVersion}` +
        (changed.length ? `（已更新: ${changed.join(', ')}）` : '（无文件变更）'),
    )
  }
}

main()
