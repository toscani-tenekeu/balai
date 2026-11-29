import { existsSync } from 'node:fs'
import { backend } from './pm.ts'
import { lines, readText, run } from './sys.ts'

/** Package details the Packages page needs, for each package manager. */

const id = () => backend?.id ?? null

/** Files a package installed. */
export async function packageFiles(name: string): Promise<string[]> {
  switch (id()) {
    case 'apt': {
      const base = name.split(':')[0]!
      for (const file of [`/var/lib/dpkg/info/${name}.list`, `/var/lib/dpkg/info/${base}.list`]) {
        if (existsSync(file)) return lines(readText(file))
      }
      // Architecture-qualified names (libc6:amd64) keep their list under that name.
      const found = await run(['dpkg-query', '-L', name], { timeout: 30_000 })
      return lines(found.stdout).filter((line) => line.startsWith('/'))
    }
    case 'dnf':
    case 'yum':
    case 'zypper':
      return lines((await run(['rpm', '-ql', name], { timeout: 30_000 })).stdout).filter((line) => line.startsWith('/'))
    case 'pacman':
      return lines((await run(['pacman', '-Qlq', name], { timeout: 30_000 })).stdout)
    case 'apk':
      return lines((await run(['apk', 'info', '-L', name], { timeout: 30_000 })).stdout)
        .filter((line) => !line.endsWith(':') && line.trim())
        .map((line) => `/${line.trim()}`)
    default:
      return []
  }
}

/** Packages pinned to their version, which updates leave alone. */
export async function heldPackages(): Promise<Set<string>> {
  switch (id()) {
    case 'apt':
      return new Set(lines((await run(['apt-mark', 'showhold'], { timeout: 30_000 })).stdout))
    case 'dnf':
    case 'yum': {
      const out = await run(['dnf', '-q', 'versionlock', 'list'], { timeout: 30_000 })
      return new Set(lines(out.stdout).map((line) => line.replace(/^\d+:/, '').replace(/-\d.*$/, '')))
    }
    case 'pacman': {
      const ignored = readText('/etc/pacman.conf').match(/^\s*IgnorePkg\s*=\s*(.*)$/m)?.[1]
      return new Set(ignored ? ignored.trim().split(/\s+/) : [])
    }
    default:
      return new Set()
  }
}
