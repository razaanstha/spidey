import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const work = await mkdtemp(join(tmpdir(), 'spidey-favicons-'));
const app = fileURLToPath(new URL('../dist/Spidey.app/Contents/MacOS/spidey-desktop', import.meta.url));
const png = await readFile(new URL('../assets/app-icon.png', import.meta.url));
const svg = Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M0 0h32v32H0z" fill="#354e39"/></svg>');
const icoHeader = Buffer.alloc(22);
icoHeader.writeUInt16LE(1, 2); // ICO type
icoHeader.writeUInt16LE(1, 4); // One image
icoHeader[6] = png.readUInt32BE(16); // PNG IHDR width
icoHeader[7] = png.readUInt32BE(20); // PNG IHDR height
icoHeader.writeUInt16LE(1, 10); // Color planes
icoHeader.writeUInt16LE(32, 12);
icoHeader.writeUInt32LE(png.length, 14);
icoHeader.writeUInt32LE(icoHeader.length, 18);
const ico = Buffer.concat([icoHeader, png]);
const fixtures = [
  { path: '/assets/site.png', type: 'image/png', bytes: png, declared: true },
  { path: '/favicon.ico', type: 'image/vnd.microsoft.icon', bytes: ico, declared: false },
  { path: '/assets/site.svg', type: 'image/svg+xml', bytes: svg, declared: true },
];
const requests = fixtures.map(() => []);
const servers = fixtures.map(({ path, type, bytes, declared }, index) => createServer((request, response) => {
  requests[index].push(request.url);
  if (request.url === '/') {
    response.setHeader('content-type', 'text/html');
    response.end(declared ? `<link rel="icon" type="${type}" href="${path}">` : '<title>Fallback</title>');
  } else if (request.url === path) {
    response.setHeader('content-type', type);
    response.end(bytes);
  } else {
    response.writeHead(404).end();
  }
}).listen(0, '127.0.0.1'));

await Promise.all(servers.map(server => once(server, 'listening')));
const projects = servers.map((server, index) => ({
  id: index + 1,
  name: `Favicon fixture ${index + 1}`,
  website: `http://127.0.0.1:${server.address().port}/private/path?secret=not-sent`,
}));

async function render(name, active) {
  await writeFile(join(work, 'projects.json'), JSON.stringify({
    version: 1,
    projects: [{ id: 0, name: 'Default workspace', website: '' }, ...projects],
    active,
    tabs: projects.map(({ id }) => id),
  }));
  const tree = join(work, `${name}.tree.json`);
  await promisify(execFile)(app, ['--realtime', '--at', '2.25', '--tree', tree], {
    env: { ...process.env, SPIDER_DATA_DIR: work },
    timeout: 20_000,
  });
  return JSON.parse(await readFile(tree, 'utf8')).elements;
}

const stop = server => new Promise(resolve => server.close(resolve));

try {
  const fetched = await render('online', 1);
  for (const { id, website } of projects) {
    assert.ok(fetched.some(({ key }) => key === `project-tab-favicon-${id}`), `Missing decoded favicon for tab ${id}`);
    const stored = await readFile(join(work, 'favicons', `${id}.icon`));
    const { origin } = new URL(website);
    assert.deepEqual(stored, Buffer.concat([Buffer.from(`${origin}\n`), fixtures[id - 1].bytes]));
  }
  assert.deepEqual(requests, fixtures.map(({ path }) => ['/', path]));
  await Promise.all(servers.map(stop));

  const restored = await render('offline', null);
  for (const { id } of projects) {
    assert.ok(restored.some(({ key }) => key === `project-tab-favicon-${id}`), `Tab ${id} did not reuse its favicon offline`);
    assert.ok(restored.some(({ key }) => key === `project-home-favicon-${id}`), `Home did not reuse project ${id}'s favicon offline`);
  }
  console.log('PASS · PNG, SVG and conventional favicons, tab and Home display, and offline cache reuse');
} finally {
  await Promise.all(servers.filter(server => server.listening).map(stop));
  await rm(work, { recursive: true, force: true });
}
