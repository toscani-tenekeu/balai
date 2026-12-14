import { Show } from 'solid-js'

// A file icon in Classeur's style: a page with a folded corner and a band coloured by the kind of file.

const KINDS: Record<string, string> = {
  image: '#8a3ffc', video: '#d02670', audio: '#ee5396', code: '#0f62fe', text: '#6f6f6f', log: '#007d79',
  archive: '#b28600', disk: '#007d79', pdf: '#da1e28', doc: '#0043ce', sheet: '#198038', font: '#4589ff',
  exe: '#393939', key: '#6f6f6f', db: '#ff832b', other: '#8d8d8d',
}

const BY_EXT: Record<string, string> = {}
const add = (kind: string, exts: string) => exts.split(' ').forEach((ext) => (BY_EXT[ext] = kind))
add('image', 'png jpg jpeg gif webp svg avif bmp ico tif tiff heic')
add('video', 'mp4 webm mkv mov avi m4v ogv mpg mpeg')
add('audio', 'mp3 wav ogg oga flac m4a aac opus')
add('code', 'js mjs cjs ts tsx jsx json yaml yml toml ini conf cfg sh py rb php go rs java c h cpp cs sql html css xml lua')
add('text', 'txt md csv tsv rst')
add('log', 'log journal out err')
add('archive', 'zip jar war tar gz tgz xz txz bz2 zst 7z rar lz cpio')
add('disk', 'iso img dmg qcow2 vhd vhdx vmdk raw swap')
add('pdf', 'pdf')
add('doc', 'doc docx odt rtf')
add('sheet', 'xls xlsx ods')
add('font', 'ttf otf woff woff2')
add('exe', 'exe msi bin appimage deb rpm apk run so')
add('key', 'pem crt key pub')
add('db', 'db sqlite sqlite3 ibd frm mdb dump bak')

/** The extension shown on the band: "GZ" for a.tar.gz, "LOG" for syslog.1 → falls back on the name. */
function extension(name: string) {
  const base = name.toLowerCase().replace(/(\.\d+)+$/, '')
  const dot = base.lastIndexOf('.')
  return dot > 0 ? base.slice(dot + 1) : ''
}

export function kindOf(path: string) {
  const name = path.slice(path.lastIndexOf('/') + 1)
  const ext = extension(name)
  if (BY_EXT[ext]) return BY_EXT[ext]!
  if (/\/log\/|\.log(\.|$)/.test(path.toLowerCase())) return 'log'
  return ext ? 'other' : 'text'
}

export function FileIcon(props: { path: string; size?: number }) {
  const kind = () => kindOf(props.path)
  const color = () => KINDS[kind()] ?? KINDS.other!
  const size = () => props.size ?? 20
  return (
    <svg width={size()} height={size()} viewBox="0 0 48 48" aria-hidden="true" style={{ 'flex-shrink': 0 }}>
      <path d="M11 4h18l10 10v28a2 2 0 0 1-2 2H11a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z" fill="var(--file-page)" stroke="var(--file-edge)" stroke-width="1.2" />
      <path d="M29 4v8a2 2 0 0 0 2 2h8" fill="var(--file-fold)" stroke="var(--file-edge)" stroke-width="1.2" stroke-linejoin="round" />
      <rect x="5" y="27" width="28" height="12" rx="2.5" fill={color()} />
      <g fill={color()} fill-opacity=".85">
        <Show when={kind() === 'image'} fallback={
          <Show when={kind() === 'archive'} fallback={<><rect x="14" y="15" width="14" height="2" rx="1" /><rect x="14" y="20" width="18" height="2" rx="1" /></>}>
            <path d="M21 6h3v2h-3zm3 2h3v2h-3zm-3 2h3v2h-3zm3 2h3v2h-3zm-3 2h3v2h-3zm0 3h6v5h-6z" />
          </Show>
        }>
          <path d="M14 24l5-6 4 4 3-3 6 5z" />
          <circle cx="27" cy="15.5" r="2" />
        </Show>
      </g>
    </svg>
  )
}
