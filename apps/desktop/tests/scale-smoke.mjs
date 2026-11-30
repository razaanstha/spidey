import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

// Run against the signed bundle with: node apps/desktop/tests/scale-smoke.mjs
// --baseline runs the same interaction against a build with pagination.
// --quick-jump checks that a deliberately extreme scroll has loaded after 200 ms.
const baseline = process.argv.includes('--baseline');
const quickJump = process.argv.includes('--quick-jump');
const app = process.env.SPIDEY_SCALE_APP
  ? join(process.env.SPIDEY_SCALE_APP, 'Contents', 'MacOS', 'spidey-desktop')
  : fileURLToPath(new URL('../dist/Spidey.app/Contents/MacOS/spidey-desktop', import.meta.url));
const work = await mkdtemp(join(tmpdir(), 'spidey-scale-'));
const migrations = Object.values(JSON.parse(await readFile(new URL('./fixtures/browser-migrations.json', import.meta.url), 'utf8')));
const timestamp = '2026-01-01T00:00:00Z';
const projects = ['oak', 'birch', 'cedar'].map((name, index) => ({
  id: index + 1,
  name,
  website: `https://${name}.fixture.test/`,
  rowCount: [12000, 15000, 18000][index],
}));

async function seedProject(project) {
  const directory = join(work, 'projects', String(project.id));
  await mkdir(directory, { recursive: true });
  const database = new DatabaseSync(join(directory, 'spider.sqlite'));
  try {
    for (const [index, sql] of migrations.entries()) {
      database.exec(sql);
      database.prepare('INSERT INTO schema_migrations VALUES (?, ?)').run(index + 1, timestamp);
    }
    database.exec('BEGIN');
    database.prepare("INSERT INTO crawls VALUES ('fixture', 'default', 'completed', ?, ?, ?)")
      .run(timestamp, timestamp, project.website);
    database.prepare("INSERT INTO crawl_settings VALUES ('fixture', '{}')").run();
    const insertUrl = database.prepare(`
      INSERT INTO urls (id, crawl_id, original_url, normalized_url, final_url, state, depth, first_discovery_at)
      VALUES (?, 'fixture', ?, ?, ?, 'completed', 1, ?)
    `);
    const insertFetch = database.prepare(`
      INSERT INTO fetches (id, crawl_id, url_id, attempt, status, content_type, size_bytes, fetched_at, size_state, body_state)
      VALUES (?, 'fixture', ?, 1, 200, 'text/html', 1024, ?, 'measured', 'complete')
    `);
    const insertMetadata = database.prepare(`
      INSERT INTO page_metadata (url_id, title, word_count, indexability) VALUES (?, ?, 250, 'indexable')
    `);
    for (let index = 0; index < project.rowCount; index++) {
      const id = `url-${index}`;
      const url = `${project.website}article-${String(index).padStart(5, '0')}`;
      insertUrl.run(id, url, url, url, timestamp);
      insertFetch.run(`fetch-${index}`, id, timestamp);
      insertMetadata.run(id, `${project.name} article ${index}`);
    }
    database.exec('COMMIT');
  } finally {
    database.close();
  }
}

const scroll = (t, dy, dur) => ({ t, type: 'scroll', x: 210, y: 320, dy, dur });
const tab = (t, id) => ({ t, type: 'tap', key: `project-tab-${id}` });
const interactions = [
  scroll(1.0, -1050, .55), scroll(1.8, -11000, .75),
  tab(2.9, 2), scroll(3.4, -18500, .9),
  tab(4.6, 3), scroll(5.2, -250000, .9),
  tab(6.4, 2), tab(6.8, 3), tab(7.2, 1),
];

async function render(name, at, events = interactions) {
  const registry = { version: 1, tabs: projects.map(project => project.id), active: 1,
    projects: [{ id: 0, name: 'Default workspace', website: '' }, ...projects] };
  const script = join(work, `${name}.json`);
  const tree = join(work, `${name}.tree.json`);
  await writeFile(join(work, 'projects.json'), JSON.stringify(registry));
  await writeFile(script, JSON.stringify(events.filter(({ t }) => t < at)));
  const { stderr } = await promisify(execFile)(app, [
    '--size', '1000x670', '--fps', '60', '--realtime', '--at', String(at), '--script', script, '--tree', tree,
  ], { env: { ...process.env, SPIDER_DATA_DIR: work }, timeout: 45000, maxBuffer: 2e6 });
  return { elements: JSON.parse(await readFile(tree, 'utf8')).elements, stderr };
}

function assertResults(elements, project, minimumIndex) {
  const texts = elements.flatMap(({ text }) => text ? [text] : []);
  assert.ok(texts.includes(`Found ${project.rowCount}`),
    `Shows all ${project.rowCount} results for ${project.name}. Visible text: ${texts.slice(0, 60).join(' | ')}`);
  assert.ok(!elements.some(({ key }) => ['paging', 'prev', 'next'].includes(key)), 'No pagination controls');
  const viewport = elements.find(({ key }) => key === 'table-rows')?.rect;
  assert.ok(viewport, 'Virtual result viewport exists');
  const mounted = elements.filter(({ key }) => /^crawl-row-\d+$/.test(key ?? ''));
  assert.ok(mounted.length > 0 && mounted.length < 80, `Expected bounded mounts, found ${mounted.length}`);
  const visible = mounted.filter(({ rect: [, y, , height] }) => y < viewport[1] + viewport[3] && y + height > viewport[1]);
  assert.ok(visible.length > 0, `No visible rows for ${project.name}`);
  const firstIndex = Math.min(...visible.map(({ key }) => Number(key.slice('crawl-row-'.length))));
  assert.ok(firstIndex >= minimumIndex && firstIndex < project.rowCount, `${project.name} scrolled to row ${firstIndex}, expected at least ${minimumIndex}`);
  for (const row of visible) {
    const addresses = elements
      .filter(({ path, text }) => path?.startsWith(`${row.path}/`) && text?.includes('/article-'))
      .map(({ text }) => text);
    assert.ok(addresses.length > 0, `${project.name} renders an address at ${row.key}`);
    assert.ok(addresses.every(address => address.startsWith(project.website)), `${row.key} displays URLs for ${project.name}`);
  }
  return firstIndex;
}

try {
  for (const project of projects) await seedProject(project);
  const { elements, stderr } = await render('three-projects', 7.85);
  const frameSummary = stderr.split('\n').filter(line => /rune:.*(?:frame cpu|animating frames)/.test(line));
  assert.equal(frameSummary.length, 3, `Missing Rune frame metrics\n${stderr}`);
  console.log(`Rune benchmark with ${projects.reduce((total, project) => total + project.rowCount, 0).toLocaleString('en-US')} results across three projects`);
  for (const line of frameSummary) console.log(line);
  if (!baseline) {
    const restored = assertResults(elements, projects[0], 200);
    const first = assertResults((await render('oak-before-switch', 2.8)).elements, projects[0], 200);
    assert.ok(Math.abs(restored - first) <= 1, `Tab restores its own scroll position (row ${first} → ${restored})`);
    const second = assertResults((await render('birch-before-switch', 4.5)).elements, projects[1], 300);
    // Give SQLite a bounded settling interval after the deliberately extreme jump.
    const cedar = await render('cedar-after-jump', quickJump ? 6.3 : 7.1, interactions.slice(0, 6));
    const third = assertResults(cedar.elements, projects[2], 6000);
    const searched = await render('search-after-deep-scroll', 3.95, [
      ...interactions.slice(0, 2),
      { t: 2.9, type: 'tap', key: 'result-search' },
      { t: 3.05, type: 'paste', text: 'article-09830' },
      { t: 3.15, type: 'key', name: 'Enter' },
    ]);
    assert.equal(assertResults(searched.elements, { ...projects[0], rowCount: 1 }, 0), 0);
    assert.ok(searched.elements.some(({ text }) => text === `${projects[0].website}article-09830`),
      'Search from a deep scroll position shows the new result at the top');
    console.log(`PASS · bounded, page-free scrolling across rows ${first}, ${second}, and ${third}, with tab position restored`);
  }
} finally {
  await rm(work, { recursive: true, force: true });
}
