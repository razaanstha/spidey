import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const desktop = join(root, 'apps', 'desktop');
const dist = join(desktop, 'dist', 'bundles');
const [version] = execFileSync(process.execPath, [join(root, 'scripts', 'release-version.mjs')], { encoding: 'utf8' }).trim().split(' ');
const [mode, ...extra] = process.argv.slice(2);
const windows = process.platform === 'win32';
const suffix = windows ? '.exe' : '';
const platform = windows ? 'windows' : 'linux';
if (process.arch !== 'x64' || (!windows && process.platform !== 'linux')) {
  throw new Error('Portable packaging currently targets x64 Windows and Linux.');
}
if (extra.length || (mode !== undefined && !['--test-rust', '--test-bundle'].includes(mode))) {
  throw new Error('Usage: node scripts/build-portable-desktop.mjs [--test-rust|--test-bundle]');
}
const archive = `Spidey-${version}-${platform}-x64.zip`;
const tar = windows ? join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe') : 'tar';

function run(command, args, options = {}) {
  execFileSync(command, args, { stdio: 'inherit', cwd: root, ...options });
}

function rust(command, options) {
  const env = { ...process.env, SPIDEY_RELEASE_VERSION: version };
  run('cargo', ['+1.98.1', command, '--release', '--locked', ...options], {
    env: { ...env, CARGO_TARGET_DIR: join(root, 'target') },
  });
  // The desktop lock uses crates.io. The crawler workspace has its own registry source.
  run('cargo', ['+1.99.1', command, '--release', '--locked', '--manifest-path', join(desktop, 'Cargo.toml')], {
    cwd: tmpdir(),
    env: { ...env, CARGO_TARGET_DIR: join(desktop, 'target') },
  });
}

function checksum(file) {
  return `${createHash('sha256').update(readFileSync(file)).digest('hex')}  ${archive}\n`;
}

if (mode === '--test-rust') {
  rust('test', ['--workspace']);
} else if (mode === '--test-bundle') {
  const zip = join(dist, archive);
  if (readFileSync(`${zip}.sha256`, 'utf8') !== checksum(zip)) throw new Error('Portable package checksum mismatch.');
  const work = mkdtempSync(join(tmpdir(), 'spidey-package-'));
  try {
    if (windows) run(tar, ['-xf', zip, '-C', work]);
    else run('unzip', ['-q', zip, '-d', work]);
    const packageDir = join(work, 'Spidey');
    const app = join(packageDir, `spidey-desktop${suffix}`);
    const engine = join(packageDir, `spider-native${suffix}`);
    const actual = execFileSync(app, ['--version'], { encoding: 'utf8', timeout: 10_000 }).trim();
    if (actual !== `Spidey ${version}`) throw new Error(`Unexpected app version: ${actual}`);
    run(process.execPath, [join(desktop, 'tests', 'packaged-smoke.mjs'), engine]);
    run(process.execPath, [join(desktop, 'tests', 'projects-smoke.mjs'), app]);
  } finally {
    rmSync(work, { recursive: true, force: true, maxRetries: 5 });
  }
} else {
  rust('build', ['-p', 'spider-native']);
  mkdirSync(dist, { recursive: true });
  const stage = mkdtempSync(join(dist, '.stage-'));
  try {
    const bundle = join(stage, 'Spidey');
    mkdirSync(join(bundle, 'Licenses'), { recursive: true });
    copyFileSync(join(desktop, 'target', 'release', `spidey-desktop${suffix}`), join(bundle, `spidey-desktop${suffix}`));
    copyFileSync(join(root, 'target', 'release', `spider-native${suffix}`), join(bundle, `spider-native${suffix}`));
    writeFileSync(join(bundle, 'VERSION'), `${version}\n`);
    for (const [source, filename] of [
      ['LICENSE', 'Spidey-LICENSE.txt'],
      ...['OPENCODE-RUNE-LICENSE.txt', 'PHOSPHOR-ICONS-LICENSE.txt', 'QUICKJS-LICENSE.txt', 'RQUICKJS-LICENSE.txt'].map(file => [`apps/desktop/assets/${file}`, file]),
      ...['Inter-LICENSE.txt', 'OpenMono-OFL.txt'].map(file => [`apps/desktop/assets/fonts/${file}`, file]),
    ]) {
      copyFileSync(join(root, source), join(bundle, 'Licenses', filename));
    }
    const zip = join(stage, archive);
    if (windows) run(tar, ['-a', '-cf', zip, 'Spidey'], { cwd: stage });
    else run('zip', ['-qr', zip, 'Spidey'], { cwd: stage });
    writeFileSync(`${zip}.sha256`, checksum(zip));
    renameSync(zip, join(dist, archive));
    renameSync(`${zip}.sha256`, join(dist, `${archive}.sha256`));
    console.log(join(dist, archive));
  } finally {
    rmSync(stage, { recursive: true, force: true, maxRetries: 5 });
  }
}
