// After `vite build`: gzips every file at the highest level. Balai serves the .gz bytes
// as they are, embedded in the binary by build.rs, and checks the size budget of the
// first page load: index.html, its CSS, the entry and every chunk it imports statically.
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const out = 'dist'
const BUDGET = 90 * 1024

const walk = (d: string): string[] =>
  readdirSync(d).flatMap((f) => (statSync(join(d, f)).isDirectory() ? walk(join(d, f)) : [join(d, f)]))

const html = readFileSync(join(out, 'index.html'), 'utf8')
const initial = new Set(['index.html'])
const follow = (f: string) => {
  if (initial.has(f)) return
  initial.add(f)
  if (!f.endsWith('.js')) return
  const code = readFileSync(join(out, f), 'utf8')
  for (const m of code.matchAll(/import\s*(?:[^"'()]*?from\s*)?["']\.\/([^"']+)["']/g)) follow(`assets/${m[1]}`)
}
for (const m of html.matchAll(/(?:src|href)="\/([^"]+\.(?:js|css))"/g)) follow(m[1])

let first = 0
let total = 0
for (const f of walk(out)) {
  if (f.endsWith('.gz')) continue
  const gz = Bun.gzipSync(readFileSync(f), { level: 9 })
  writeFileSync(f + '.gz', gz)
  total += gz.length
  if (initial.has(f.slice(out.length + 1))) first += gz.length
}
console.log(`web: initial ${(first / 1024).toFixed(1)} KB gz, total ${(total / 1024).toFixed(1)} KB gz`)
if (first > BUDGET) {
  console.error(`web: the initial download is over the ${BUDGET / 1024} KB budget`)
  process.exit(1)
}
