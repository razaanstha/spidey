import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const app = fileURLToPath(new URL('../dist/Spidey.app/Contents/MacOS/spidey-desktop', import.meta.url));
const work = await mkdtemp(join(tmpdir(), 'spidey-window-'));
const registryPath = join(work, 'projects.json');

async function inspect(name, options, events = [], size = '780x570') {
  const tree = join(work, `${name}.tree.json`);
  const script = join(work, `${name}.json`);
  await writeFile(script, JSON.stringify(events));
  const { stderr } = await promisify(execFile)(app, ['--size', size, '--tree', tree, '--script', script, ...options], {
    env: { ...process.env, SPIDER_DATA_DIR: work },
    timeout: 12_000,
  });
  const { elements } = JSON.parse(await readFile(tree, 'utf8'));
  if (options.includes('--chrome')) {
    const lights = stderr.match(/traffic lights at \[([\d.]+), ([\d.]+), ([\d.]+), ([\d.]+)\], (\d+) overlapping elements/);
    assert.ok(lights, 'Rune reports the traffic-light geometry');
    const [lightX, lightY, , lightHeight, overlaps] = lights.slice(1).map(Number);
    const [homeX, homeY, , homeHeight] = rect(elements, 'home-tab');
    assert.ok(lightX > 0 && lightX < homeX, 'Window controls precede Home');
    assert.equal(overlaps, 0, 'No titlebar content overlaps the window controls');
    assert.equal(lightY + lightHeight / 2, homeY + homeHeight / 2, 'Window controls align with Home vertically');
  }
  return elements;
}

function rect(tree, key) {
  const element = tree.find(element => element.key === key);
  assert.ok(element?.rect, `Missing ${key} in the rendered window`);
  return element.rect;
}

function withinWindow([x, y, w, h]) {
  return x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= 781 && y + h <= 571;
}

async function seedCrawl(rowCount) {
  const migrations = JSON.parse(await readFile(new URL('./fixtures/browser-migrations.json', import.meta.url), 'utf8'));
  const database = new DatabaseSync(join(work, 'spider.sqlite'));
  const site = 'https://fixture.test/';
  const timestamp = '2026-01-01T00:00:00Z';
  try {
    for (const [index, sql] of Object.values(migrations).entries()) {
      database.exec(sql);
      database.prepare('INSERT INTO schema_migrations VALUES (?, ?)').run(index + 1, timestamp);
    }
    database.exec('BEGIN');
    database.prepare(`
      INSERT INTO crawls VALUES ('fixture', 'default', 'completed', ?, ?, ?)
    `).run(timestamp, timestamp, site);
    database.prepare("INSERT INTO crawl_settings VALUES ('fixture', '{}')").run();
    const insertUrl = database.prepare(`
      INSERT INTO urls (id, crawl_id, original_url, normalized_url, final_url, state, depth, first_discovery_at)
      VALUES (?, 'fixture', ?, ?, ?, 'completed', 1, ?)
    `);
    const insertFetch = database.prepare(`
      INSERT INTO fetches (id, crawl_id, url_id, attempt, status, content_type, size_bytes, fetched_at, size_state, body_state)
      VALUES (?, 'fixture', ?, 1, 200, 'text/html', 1024, ?, 'measured', 'complete')
    `);
    for (let index = 0; index < rowCount; index++) {
      const url = `${site}entry-${String(index).padStart(3, '0')}`;
      insertUrl.run(`url-${index}`, url, url, url, timestamp);
      insertFetch.run(`fetch-${index}`, `url-${index}`, timestamp);
    }
    database.exec('COMMIT');
  } finally {
    database.close();
  }
}

function assertVirtualizedResults(tree, rowCount) {
  assert.ok(tree.some(element => element.text === `Found ${rowCount}`), 'The result count includes all rows');
  const rows = tree.filter(element => element.role === 'row' && element.key?.startsWith('crawl-row-'));
  assert.ok(rows.length > 0 && rows.length < rowCount / 2, `Expected a bounded set of mounted rows, found ${rows.length}`);
  const [, viewportY, , viewportHeight] = rect(tree, 'table-rows');
  return rows.filter(({ rect: [, y, , height] }) => y < viewportY + viewportHeight && y + height > viewportY);
}

const projects = Array.from({ length: 13 }, (_, id) => ({
  id,
  name: id === 0 ? 'Default workspace' : `Project ${id}`,
  website: id === 0 ? '' : `https://project-${id}.example/`,
}));
const tabs = projects.slice(1).map(project => project.id);

try {
  const inspector = await inspect('compact-inspector', ['--scene', 'crawl-settings', '--chrome', '--at', '.5']);
  const wide = await inspect('wide-inspector', ['--scene', 'crawl-settings', '--chrome', '--at', '.5'], [], '1240x800');
  for (const tree of [inspector, wide]) {
    const [, , sidebarWidth, sidebarHeight] = rect(tree, 'close-sidebar');
    const [, , inspectorWidth, inspectorHeight] = rect(tree, 'close-inspector');
    assert.deepEqual([sidebarWidth, sidebarHeight], [inspectorWidth, inspectorHeight], 'Panel close targets match');
    const [x, y, drawerWidth, drawerHeight] = rect(tree, 'crawl-settings-drawer');
    assert.deepEqual([x + drawerWidth, y, drawerHeight], [rect(tree, 'spidey')[2], 0, rect(tree, 'spidey')[3]]);
    const [, top, , height] = rect(tree, 'website');
    for (const key of ['start', 'export', 'workspace-tools']) {
      const [, controlTop, , controlHeight] = rect(tree, key);
      assert.deepEqual([controlTop, controlHeight], [top, height], `${key} shares the crawl toolbar baseline and height`);
    }
  }
  for (const key of ['desktop-navigation', 'result-search', 'workspace', 'crawl-settings-drawer', 'inspector', 'statusbar']) {
    assert.ok(withinWindow(rect(inspector, key)), `${key} fits at the minimum window size`);
  }
  assert.ok(rect(inspector, 'result-search')[2] >= 180, 'The settings drawer preserves the underlying search width');
  assert.ok(rect(inspector, 'table-rows')[3] >= 35, 'At least one crawl row remains visible alongside evidence');

  await writeFile(registryPath, JSON.stringify({ version: 1, projects, tabs, active: 11 }));
  const restored = await inspect('restore-overflow', ['--realtime', '--at', '1.25']);
  const [viewportX, , viewportWidth] = rect(restored, 'project-tabs-viewport');
  const [tabX, , tabWidth] = rect(restored, 'project-tab-11');
  assert.ok(tabX >= viewportX - 1 && tabX + tabWidth <= viewportX + viewportWidth + 1, 'The restored active tab is visible in an overflowing strip');
  const [closeX, , closeWidth] = rect(restored, 'project-close-11');
  assert.ok(closeX >= tabX + tabWidth - 1 && closeX + closeWidth <= viewportX + viewportWidth - 23,
    'The restored tab close target sits clear of the strip fade');
  assert.ok(withinWindow(rect(restored, 'home-tab')), 'Home stays visible as projects scroll');

  await inspect('keyboard-home', ['--realtime', '--at', '1.15'], [
    { t: .65, type: 'key', name: '1', cmd: true },
  ]);
  assert.equal(JSON.parse(await readFile(registryPath, 'utf8')).active, null, 'Command–1 opens Home');
  await inspect('tab-actions', ['--realtime', '--at', '3.3'], [
    { t: .6, type: 'tap', key: 'project-tab-list' },
    { t: .9, type: 'menu-pick', id: '1' },
    { t: 1.55, type: 'drag', key: 'project-tab-1', dx: 123, dy: 0, dur: .35 },
    { t: 2.35, type: 'secondary-click', key: 'project-tab-1' },
    { t: 2.8, type: 'menu-pick', id: 'right' },
  ]);
  const registry = JSON.parse(await readFile(registryPath, 'utf8'));
  assert.equal(registry.active, 1);
  assert.deepEqual(registry.tabs, [2, 1], 'Drag reorders project tabs and Close tabs to the right respects the new order');
  console.log('PASS · minimum-size workspace layout, overflow, restored tab visibility, drag reorder, and tab menu');

  const rowCount = 450;
  await seedCrawl(rowCount);
  await writeFile(registryPath, JSON.stringify({ version: 1, projects, tabs: [0], active: 0 }));
  const initial = await inspect('large-crawl-initial', ['--realtime', '--at', '1.25']);
  assert.ok(initial.some(element => element.text === 'Saved workspace'), 'Legacy crawl data still opens from its saved tab');
  const first = assertVirtualizedResults(initial, rowCount).find(row => row.key === 'crawl-row-0');
  assert.ok(first, 'The first row is visible initially');
  const wideGrid = await inspect('wide-grid', ['--realtime', '--at', '2.05'], [
    { t: 1.15, type: 'tap', key: 'tab-response-codes' },
  ], '2400x800');
  const [, , gridWidth] = rect(wideGrid, 'grid');
  const headerPath = wideGrid.find(element => element.key === 'table-header').path;
  const headers = wideGrid.filter(element => element.path.startsWith(`${headerPath}/`) && element.role === 'columnheader');
  assert.ok(headers.length > 0 && headers.reduce((width, header) => width + header.rect[2], 0) < gridWidth,
    'The visible columns leave extra room in the results pane');
  for (const key of ['table-header', 'table-rows', 'crawl-row-0']) {
    assert.equal(rect(wideGrid, key)[2], gridWidth, `${key} fills the available width`);
  }
  const [tableX, tableY, , tableHeight] = rect(initial, 'table-rows');
  const scrolled = await inspect('large-crawl-scrolled', ['--realtime', '--at', '2.25'], [
    { t: 1.2, type: 'scroll', x: tableX + 120, y: tableY + tableHeight / 2, dy: -12000, dur: .45 },
  ]);
  assert.ok(assertVirtualizedResults(scrolled, rowCount).some(row => /^crawl-row-3\d{2}$/.test(row.key)), 'Scrolling reveals rows beyond the former page boundary');
  assert.ok(!scrolled.some(({ key }) => ['paging', 'prev', 'next'].includes(key)), 'No pagination controls');
  const keyboard = await inspect('large-crawl-keyboard', ['--realtime', '--at', '2.6'], [
    { t: 1.2, type: 'tap', key: first.key },
    ...Array.from({ length: 20 }, (_, index) => ({ t: 1.35 + index * .045, type: 'key', name: 'Down' })),
  ]);
  assert.ok(assertVirtualizedResults(keyboard, rowCount).some(row => row.key === 'crawl-row-20'), 'Arrow navigation reveals results beyond the initial viewport');
  console.log('PASS · large crawl results mount visible rows and support wheel and keyboard scrolling');

  const addressHeader = 'sort-Address';
  const handle = 'resize-column-Address';
  const originalWidth = rect(initial, addressHeader)[2];
  const resized = await inspect('column-resize', ['--realtime', '--at', '2.75'], [
    { t: 1.15, type: 'drag', key: handle, dx: 68, dy: 0, dur: .35 },
    { t: 2.1, type: 'tap', key: handle },
    { t: 2.25, type: 'key', name: 'Left' },
  ]);
  const resizedWidth = rect(resized, addressHeader)[2];
  assert.equal(resizedWidth, originalWidth + 56, 'Dragging widens the column and Left resizes it by one step');
  const firstPath = resized.find(element => element.key === first.key)?.path;
  const addressCell = resized.find(element => element.path?.startsWith(`${firstPath}/`) && element.text?.endsWith('/entry-000'));
  assert.equal(addressCell?.rect?.[2], resizedWidth + rect(resized, handle)[2], 'Visible result cells use the same width as the full header');

  const saved = await inspect('column-reopen', ['--realtime', '--at', '1.2']);
  assert.equal(rect(saved, addressHeader)[2], resizedWidth, 'The workspace restores column width after relaunch');
  const reset = await inspect('column-reset', ['--realtime', '--at', '1.6'], [
    { t: 1.15, type: 'double-click', key: handle },
  ]);
  assert.equal(rect(reset, addressHeader)[2], originalWidth, 'Double-click restores the default width');
  console.log('PASS · dragging, keyboard resizing, workspace persistence, and column reset');

  const database = new DatabaseSync(join(work, 'spider.sqlite'));
  try {
    database.exec(`
      INSERT INTO issues VALUES ('response.not_found', '1', 'Not found', 'high');
      INSERT INTO issues VALUES ('title.missing', '1', 'Missing title', 'medium');
      INSERT INTO issue_occurrences VALUES ('not-found', 'fixture', 'url-3', 'response.not_found', '1', '{}');
      INSERT INTO issue_occurrences VALUES ('missing-title', 'fixture', 'url-7', 'title.missing', '1', '{}');
    `);
  } finally {
    database.close();
  }
  const issueActions = [
    { t: 1.0, type: 'tap', key: 'tab-issues' },
    { t: 1.4, type: 'tap', key: 'result-filter' },
  ];
  const groups = await inspect('issue-groups', ['--realtime', '--at', '1.65'], issueActions);
  assert.ok(groups.some(element => element.text === 'Not found (1)'), 'The Issues filter lists rule occurrence counts');
  assert.ok(groups.some(element => element.text === 'Missing title (1)'), 'Multiple issue rules are available');
  assert.ok(!groups.some(element => ['summaries', 'summaries-menu', 'sidebar'].includes(element.key)), 'Issues uses the full workspace width');
  const selectedIssue = { t: 1.65, type: 'tap', key: 'issue-filter-response.not_found' };
  const filtered = await inspect('issue-filtered', ['--realtime', '--at', '2.15'], [...issueActions, selectedIssue]);
  const issueRows = tree => tree.filter(element => element.role === 'row' && element.key?.startsWith('crawl-row-'));
  assert.equal(issueRows(filtered).length, 1, 'Filtering shows only the URL with the selected issue');
  assert.ok(filtered.some(element => element.text === 'https://fixture.test/entry-003'));
  const cleared = await inspect('issue-filter-reset', ['--realtime', '--at', '2.95'], [
    ...issueActions, selectedIssue,
    { t: 2.15, type: 'tap', key: 'result-filter' },
    { t: 2.45, type: 'tap', key: 'issue-filter-all' },
  ]);
  assert.equal(issueRows(cleared).length, 2, 'All issues restores the complete results');
  console.log('PASS · Issues tab, rule counts, filtered URLs, and clear filter');
} finally {
  await rm(work, { recursive: true, force: true });
}
