import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { lstat, mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { basename, isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const argv = process.argv.slice(2);
const root = fileURLToPath(new URL('../', import.meta.url));
const pins = JSON.parse(await readFile(join(root, 'shared-inputs.json'), 'utf8'));
const hash = (bytes, algorithm) => createHash(algorithm).update(bytes).digest();

async function directory(path) {
  await mkdir(path, { recursive: true });
  assert.ok((await lstat(path)).isDirectory(), 'Staging path must be a real directory.');
}

async function stage(path, bytes) {
  try { await writeFile(path, bytes, { flag: 'wx' }); }
  catch (error) {
    if (error.code !== 'EEXIST') throw error;
    assert.ok((await lstat(path)).isFile(), 'Existing staged file is invalid.');
    assert.deepEqual(await readFile(path), bytes, 'Existing staged file has a different digest.');
  }
}

function verifyBytes(bytes, pin) {
  assert.equal(bytes.length, pin.bytes, `Artifact size mismatch for ${pin.file}.`);
  assert.equal(hash(bytes, 'sha256').toString('hex'), pin.sha256, `Artifact SHA-256 mismatch for ${pin.file}.`);
  if (pin.integrity) {
    assert.equal('sha512-' + hash(bytes, 'sha512').toString('base64'), pin.integrity, `Integrity mismatch for ${pin.file}.`);
  }
  return bytes;
}

async function readLocal(path, pin) {
  assert.equal(basename(path), pin.file, 'Artifact basename differs from pin.');
  assert.ok((await lstat(path)).isFile(), 'Artifact must be a real local file.');
  return verifyBytes(await readFile(path), pin);
}

async function fetchPublic(pin) {
  assert.ok(pin.url && pin.url.startsWith('https://github.com/OpenAstronautics/'), `Invalid release URL for ${pin.file}`);
  const response = await fetch(pin.url);
  assert.ok(response.ok, `Download failed for ${pin.url}: HTTP ${response.status}`);
  return verifyBytes(Buffer.from(await response.arrayBuffer()), pin);
}

let npmBytes, hostBytes;
if (argv.length === 1 && argv[0] === '--download') {
  npmBytes = await Promise.all(pins.npm.map(fetchPublic));
  hostBytes = await fetchPublic(pins.host);
} else {
  assert.equal(argv.length, 2, 'Usage: node scripts/provision-shared.mjs --download | <npm-directory> <host-crate>');
  assert.ok(argv.every(isAbsolute), 'Use absolute local artifact paths.');
  const [source, crate] = argv.map(value => resolve(value));
  npmBytes = await Promise.all(pins.npm.map(pin => readLocal(join(source, pin.file), pin)));
  hostBytes = await readLocal(crate, pins.host);
}

const webRoot = join(root, 'web', '.ait');
const rustRoot = join(root, '.ait');
for (const folder of [webRoot, rustRoot, join(webRoot, 'shared'), join(rustRoot, 'shared')]) await directory(folder);
await Promise.all(pins.npm.map((pin, index) => stage(join(webRoot, 'shared', pin.file), npmBytes[index])));
const hostRoot = join(rustRoot, 'shared');
const archive = join(hostRoot, pins.host.file);
await stage(archive, hostBytes);

const prefix = pins.host.name + '-' + pins.host.version;
const existing = join(hostRoot, prefix);
const tar = join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe');
const names = execFileSync(tar, ['-tf', archive], { encoding: 'utf8', windowsHide: true }).trim().split(/\r?\n/);
const allowed = [
  '.cargo_vcs_info.json', 'Cargo.lock', 'Cargo.toml', 'Cargo.toml.orig', 'LICENSE', 'NOTICE',
  'src/bin/ait-sdk-preflight.rs', 'src/grant.rs', 'src/lib.rs', 'src/local_path.rs',
  'src/sidecar.rs', 'src/sidecar/job.rs', 'src/webview2.rs',
].map(name => prefix + '/' + name);
assert.deepEqual(names.slice().sort(), allowed.slice().sort(), 'Unexpected host archive inventory.');
const detail = execFileSync(tar, ['-tvf', archive], { encoding: 'utf8', windowsHide: true }).trim().split(/\r?\n/);
assert.ok(detail.length === allowed.length && detail.every(line => line.startsWith('-')), 'Host archive must contain only regular files.');

const fresh = await mkdtemp(join(hostRoot, 'verify-'));
try {
  execFileSync(tar, ['-xf', archive, '-C', fresh], { windowsHide: true });
  const vcs = JSON.parse(await readFile(join(fresh, prefix, '.cargo_vcs_info.json'), 'utf8'));
  assert.equal(vcs.git?.sha1, pins.host.commit, 'SDK host source pin differs.');
  assert.ok(!vcs.git?.dirty && vcs.path_in_vcs === 'host', 'SDK host archive is not a clean source seal.');
  let current;
  try { current = await lstat(existing); } catch (error) { if (error.code !== 'ENOENT') throw error; }
  if (!current) {
    await rename(join(fresh, prefix), existing);
  } else {
    assert.ok(current.isDirectory(), 'Existing host staging path is invalid.');
    for (const name of allowed) {
      const relative = name.slice(prefix.length + 1);
      const old = join(existing, relative);
      assert.ok((await lstat(old)).isFile());
      assert.deepEqual(await readFile(old), await readFile(join(fresh, name)), 'Staged SDK source differs.');
    }
  }
} finally {
  await rm(fresh, { recursive: true, force: true }).catch(() => {});
}
console.log('Verified pinned public AIT UI, SDK, and SDK Host build artifacts.');
