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
  files('dist').filter((name) => name !== 'opentp.json'),
)
writeFileSync('dist/opentp.json', JSON.stringify({ inputs, assets }, null, 2) + '\n')
