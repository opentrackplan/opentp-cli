import { build } from 'vite'
import react from '@vitejs/plugin-react'
import { gzipSync } from 'node:zlib'
import { createHash } from 'node:crypto'
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'

function files(dir, prefix = '') {
  return readdirSync(dir, { withFileTypes: true })
    .filter((entry) => !entry.name.startsWith('.'))
    .flatMap((entry) =>
      entry.isDirectory() ? files(`${dir}/${entry.name}`, `${prefix}${entry.name}/`) : [prefix + entry.name],
    )
}

function hashes(root, names) {
  return Object.fromEntries(
    names.sort().map((name) => [
      name,
      createHash('sha256')
        .update(readFileSync(root + name))
        .digest('hex'),
    ]),
  )
}

const [bundle] = await build({
  configFile: false,
  plugins: [react()],
  publicDir: false,
  define: { 'process.env.NODE_ENV': '"production"' },
  build: {
    write: false,
    target: 'es2022',
    minify: 'esbuild',
    lib: { entry: 'src/site.tsx', formats: ['iife'], name: 'OfflineReference' },
  },
})
const js = bundle.output.find((item) => item.type === 'chunk')
const css = bundle.output.find((item) => item.type === 'asset' && item.fileName.endsWith('.css'))
if (!js || !css || bundle.output.length !== 2 || js.imports.length || js.dynamicImports.length)
  throw Error('Expected one classic script and one stylesheet')
const script = js.code.trim()
const style = css.source.toString().trim()
if (/<\/(?:style|script)|<!--OPENTP_DATA-->/i.test(script + style) || /@import|url\(/i.test(style))
  throw Error('Unexpected site resource')
const hash = (value) => "'sha256-" + createHash('sha256').update(value).digest('base64') + "'"
const policy = `default-src 'none'; script-src ${hash(script)}; style-src ${hash(style)}; img-src data:; connect-src 'none'; base-uri 'none'; form-action 'none'; frame-src 'none'; object-src 'none'`
const template = `<!doctype html>
<html lang="en"><head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${policy}">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="referrer" content="no-referrer">
<link rel="icon" href="data:,">
<title>OpenTrackPlan offline reference</title>
<style>${style}</style></head>
<body><div id="root">OpenTrackPlan offline reference. Enable local scripts to browse the events.</div>
<script id="plan" type="application/json"><!--OPENTP_DATA--></script>
<script>${script}</script>
</body></html>
`
const compressed = gzipSync(template, { level: 9 }).length
if (compressed > 220 * 1024) throw Error('Offline template exceeds 220 KiB compressed')
console.log(`Offline template: ${template.length} characters, ${compressed} bytes gzip`)
writeFileSync('dist/site.template', template)
const site = hashes('dist/', ['site.template'])

const inputs = hashes('', [
  ...files('src', 'src/'),
  'index.html',
  'package.json',
  'package-lock.json',
  'tsconfig.json',
  'vite.config.ts',
  'bundle.mjs',
])
const assets = hashes(
  'dist/',
  files('dist').filter((name) => name !== 'opentp.json' && name !== 'site.template'),
)
writeFileSync('dist/opentp.json', JSON.stringify({ inputs, assets, site }, null, 2) + '\n')
