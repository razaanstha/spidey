import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const app = fileURLToPath(new URL('../dist/Spidey.app/Contents/MacOS/spidey-desktop', import.meta.url));
const work = await mkdtemp(join(tmpdir(), 'spidey-controls-'));
const receivedHeaders = [];
const server = createServer((request, response) => {
  if (request.url === '/connection') {
    receivedHeaders.push(request.headers);
    setTimeout(() => {
      response.writeHead(200, { 'content-type': 'text/html' });
      response.end('<title>Connection fixture</title>');
    }, 400);
  } else if (request.url === '/slow-crawl') {
    const timer = setTimeout(() => response.end('<title>Slow crawl fixture</title>'), 6_000);
    response.once('close', () => clearTimeout(timer));
  } else if (request.url === '/javascript') {
    response.writeHead(200, { 'content-type': 'text/html' }).end(
      '<!doctype html><title>JavaScript fixture</title><body><script>document.body.insertAdjacentHTML("beforeend", \'<a href="/rendered-child">Child</a>\')</script></body>',
    );
  } else if (request.url === '/rendered-child') {
    response.writeHead(200, { 'content-type': 'text/html' }).end('<!doctype html><title>Rendered child fixture</title>');
  } else {
    response.writeHead(404).end();
  }
});
server.listen(0, '127.0.0.1');
await once(server, 'listening');

const tap = (t, key) => ({ t, type: 'tap', key });
const key = (t, name) => ({ t, type: 'key', name });
async function inspect(name, events, at, fixture = true, size = '1100x760', timeout = 15_000) {
  const tree = join(work, `${name}.tree.json`);
  const script = join(work, `${name}.json`);
  await writeFile(script, JSON.stringify(events));
  await promisify(execFile)(app, [
    ...(fixture ? ['--scene', 'inspector'] : ['--realtime']),
    '--size', size, '--script', script, '--tree', tree, '--at', String(at),
  ], { env: { ...process.env, SPIDER_DATA_DIR: work }, timeout });
  return JSON.parse(await readFile(tree, 'utf8')).elements;
}
const find = (tree, key) => tree.find(element => element.key === key);
const text = (tree, content) => tree.find(element => element.text === content);
const rect = (tree, key) => {
  const box = find(tree, key)?.rect;
  assert.ok(box, `Missing ${key}`);
  return box;
};
const bottom = ([, y, , height]) => y + height;
const right = ([x, , width]) => x + width;

try {
  const initial = await inspect('initial', [], .6);
  assert.ok(text(initial, 'Theme: Dark'), 'Spidey defaults to Dark mode');
  for (const key of ['detail-page-metadata', 'detail-duplicate-details', 'detail-image-details', 'detail-cookies']) {
    assert.ok(find(initial, key), `${key} is available in the native inspector`);
  }
  assert.ok(!find(initial, 'detail-rendered-page'), 'Browser rendering is absent from the native inspector');
  const hovered = await inspect('button-cursor', [{t:.15,type:'move',key:'workspace-tools'}], .55);
  assert.equal(find(hovered, 'workspace-tools')?.cursor, 'pointer');
  const resize = { t: .25, type: 'drag', key: 'resize-inspector', dx: 0, dy: -85, dur: .22 };
  const taller = await inspect('resize', [resize], .69);
  assert.equal(Math.round(rect(taller, 'inspector')[3] - rect(initial, 'inspector')[3]), 85);
  const reset = await inspect('reset', [resize, tap(.64, 'resize-inspector'), key(.75, 'Home')], .9);
  assert.ok(Math.abs(rect(reset, 'inspector')[3] - rect(initial, 'inspector')[3]) <= 1);
  const compact = await inspect('compact', [{ ...resize, dy: -400 }], .75, true, '780x570');
  assert.ok(rect(compact, 'table-rows')[3] >= 36, 'The compact split keeps a full result row above the inspector');
  const drawerEvents = [tap(.25, 'workspace-tools'), tap(.45, 'settings')];
  for (const [width, height, background] of [[1100, 760, initial], [780, 570, compact]]) {
    const layout = await inspect(`drawer-${width}`, drawerEvents, .85, true, `${width}x${height}`);
    const drawer = rect(layout, 'crawl-settings-drawer');
    assert.deepEqual(rect(layout, 'crawl-settings-backdrop'), [0, 0, width, height]);
    assert.deepEqual([drawer[1], right(drawer), drawer[3]], [0, width, height]);
    assert.equal(find(layout, 'crawl-settings-drawer').role, 'dialog');
    assert.ok(find(layout, 'desktop-navigation').inert);
    assert.ok(find(layout, 'close-sidebar').focused);
    assert.deepEqual(rect(layout, 'workspace'), rect(background, 'workspace'));
    assert.equal(rect(layout, 'analysis-panel')[2], rect(background, 'analysis-panel')[2]);
    assert.ok(rect(layout, 'save-crawl-settings')[1] >= bottom(rect(layout, 'sidebar-scroll')));
    assert.ok(bottom(rect(layout, 'save-crawl-settings')) < bottom(drawer));
  }
  for (const dismiss of [key(.9, 'Escape'), {t:.9,type:'tap',x:32,y:200}]) {
    const closed = await inspect(`drawer-close-${dismiss.type}`, [...drawerEvents, dismiss], 1.25);
    assert.ok(!find(closed, 'crawl-settings-drawer'));
    assert.ok(find(closed, 'inspector'), 'Dismissing settings preserves the inspected URL');
    assert.ok(find(closed, 'workspace-tools').focused);
  }
  for (const layout of [initial, compact]) {
    const workspace = rect(layout, 'workspace');
    const table = rect(layout, 'analysis-panel');
    const details = rect(layout, 'inspector');
    assert.equal(bottom(details), bottom(workspace), 'URL details reaches the bottom of the crawl area');
    assert.deepEqual([details[0], details[2]], [table[0], table[2]]);
    const resultCount = find(layout, 'result-count');
    const divider = find(layout, 'result-count-divider');
    const crawled = text(layout, 'Crawled 2').rect;
    const queue = text(layout, 'Queue 0').rect;
    assert.equal(resultCount?.text, 'Found 2');
    assert.equal(divider?.text, '|');
    assert.equal(resultCount.rect[1], crawled[1], 'The results count is in the status bar');
    assert.ok(right(resultCount.rect) < divider.rect[0] && right(divider.rect) < crawled[0] && right(crawled) < queue[0],
      'Found and its divider precede Crawled and Queue');
    assert.equal(layout.filter(element => element.text === 'Found 2').length, 1);
    const website = rect(layout, 'website');
    assert.equal(website[1] - rect(layout, 'crawl-toolbar')[1], workspace[1] - bottom(website));
    assert.deepEqual([website[1], website[3]], [rect(layout, 'start')[1], rect(layout, 'start')[3]]);
    const searchField = find(layout, 'result-search');
    const searchButton = find(layout, 'search');
    assert.deepEqual(searchButton.rect.slice(1), [searchField.rect[1], 32, searchField.rect[3]]);
    assert.equal(searchField.rect[3], 32);
    assert.ok(Math.abs(searchButton.rect[0] - right(searchField.rect)) < .02, 'Search joins the input without a gap');
    assert.equal(searchButton.fill, searchField.fill, 'Search shares the input background');
    assert.equal(searchField.borderColor, undefined, 'The search input has no outline');
    assert.equal(searchButton.borderColor, find(layout, 'view-trigger').borderColor,
      'The search button uses the toolbar divider color');
    assert.equal(rect(layout, 'analysis-navigation')[3], rect(layout, 'result-navigation')[3],
      'The Crawl and All URLs rows have the same height');
    for (const [row, controls] of [
      ['analysis-navigation', ['analysis-group', 'tab-internal', 'tab-issues']],
      ['result-navigation', ['result-filter', 'view-trigger', 'columns']],
    ]) {
      const [, y, , height] = rect(layout, row);
      for (const control of controls) {
        const [, controlY, , controlHeight] = rect(layout, control);
        assert.deepEqual([controlY, controlHeight], [y, height], `${control} fills its navigation row`);
      }
    }
    assert.equal(right(rect(layout, 'analysis-group')), rect(layout, 'tab-internal')[0]);
  }

  const lightMode = [tap(.2, 'theme'), {t:.4, type:'menu-pick', id:'light'}];
  const theme = await inspect('theme', lightMode, .6);
  assert.ok(text(theme, 'Theme: Light'), 'The plain theme dropdown changes appearance');
  const { themes:{ light } } = JSON.parse(await readFile(new URL('../assets/theme.json', import.meta.url), 'utf8'));
  for (const [key, token] of [
    ['spidey', 'background'], ['table-header', 'panel-raised'],
    ['tab-internal', 'selected'], ['crawl-row-0', 'row-selected'],
  ]) {
    assert.equal(find(theme, key)?.fill, light[token] + 'ff');
  }

  const url = `http://127.0.0.1:${server.address().port}/connection`;
  await writeFile(join(work, 'projects.json'), JSON.stringify({
    version: 1, active: 0, tabs: [0, 1],
    projects: [
      { id: 0, name: 'Connection fixture', website: url },
      { id: 1, name: 'Separate workspace', website: url },
    ],
  }));
  const mcp = [tap(.65, 'workspace-tools'), tap(.85, 'mcp'), tap(1.05, 'copy-mcp')];
  const before = await inspect('before-copy', mcp.slice(0, 2), 1.4, false);
  assert.ok(text(before, 'Copy MCP URL'));
  const copied = await inspect('copied', mcp, 1.4, false);
  assert.ok(text(copied, 'MCP URL copied.'));
  assert.deepEqual(rect(copied, 'workspace'), rect(before, 'workspace'), 'Toasts do not shift the workspace');
  assert.ok(rect(copied, 'notifications')[1] > rect(copied, 'crawl-toolbar')[1]);
  const dismissed = await inspect('dismissed', [...mcp, tap(1.35, 'dismiss-toast-1')], 1.55, false);
  assert.ok(!find(dismissed, 'notifications'));
  const expired = await inspect('expired', mcp, 6, false);
  assert.ok(!find(expired, 'notifications'));

  const connection = [tap(.65, 'workspace-tools'), tap(.85, 'test')];
  const pending = await inspect('connection-pending', connection, 1.07, false);
  assert.ok(text(pending, 'Testing connection…'));
  const verified = await inspect('connection-verified', connection, 1.7, false);
  assert.ok(text(verified, 'Connection returned HTTP 200.'));
  assert.ok(!find(verified, 'connection-toast'), 'Connection status replaces the progress toast');
  assert.ok(!find(verified, 'notice'), 'Feedback is outside the crawl toolbar layout');

  const notFound = await inspect('connection-error', [
    tap(.55, 'website'), { t: .68, type: 'key', name: 'a', cmd: true },
    { t: .78, type: 'paste', text: url.replace('/connection', '/missing') },
    tap(.90, 'workspace-tools'), tap(1.08, 'test'),
  ], 1.65, false);
  const error = text(notFound, 'Connection returned HTTP 404.');
  assert.ok(error, 'HTTP errors are shown as toast feedback');
  assert.ok(notFound.some(element => element.role === 'alert' && error.path.startsWith(element.path + '/')));
  const paste = (t, text) => ({t, type:'paste', text});
  const openSettings = [tap(.65, 'workspace-tools'), tap(.85, 'settings')];
  const requestCredentials = [
    tap(1.34, 'request-headers'), paste(1.46, 'X-Rune-Fixture: desktop'),
    tap(1.64, 'http-auth-user'), paste(1.77, 'test-user'),
    tap(1.94, 'http-auth-password'), paste(2.06, 'fixture-password')];
  const configured = await inspect('configured-connection', [
    ...openSettings, tap(1.05, 'crawler-user-agent'), paste(1.17, 'RuneFixture/1.0'),
    ...requestCredentials, tap(2.24, 'robots-mode'), { t: 2.43, type: 'menu-pick', id: 'report' },
    tap(2.65, 'save-crawl-settings'), tap(2.86, 'close-sidebar'),
    tap(3.06, 'workspace-tools'), tap(3.26, 'test'),
  ], 4.5, false, '1240x960');
  assert.ok(text(configured, 'Crawl settings saved.'));
  assert.ok(text(configured, 'Connection returned HTTP 200.'),
    configured.filter(element => element.path.includes('notifications') && element.text)
      .map(element => element.text).join(' | '));
  assert.equal(receivedHeaders.at(-1)['user-agent'],'RuneFixture/1.0');
  assert.equal(receivedHeaders.at(-1)['x-rune-fixture'],'desktop');
  assert.equal(receivedHeaders.at(-1).authorization,'Basic ' + Buffer.from('test-user:fixture-password').toString('base64'));

  const registry = await readFile(join(work, 'projects.json'), 'utf8');
  assert.doesNotMatch(registry, /X-Rune-Fixture|test-user|fixture-password/);
  assert.deepEqual(JSON.parse(registry).projects.find(({ id }) => id === 0).crawl_settings,
    { robots:'report', user_agent:'RuneFixture/1.0', javascript_rendering:false });
  const reopened = await inspect('settings-after-restart', [
    tap(.65, 'workspace-tools'), tap(.85, 'settings'),
  ], 1.1, false, '780x570');
  assert.ok(text(reopened, 'Ignore and report'));
  assert.ok(find(reopened, 'save-crawl-settings'));
  const restoredConnection = await inspect('connection-after-settings-restart', connection, 2.3, false);
  assert.ok(text(restoredConnection, 'Connection returned HTTP 200.'));
  assert.equal(receivedHeaders.at(-1)['user-agent'], 'RuneFixture/1.0');
  assert.equal(receivedHeaders.at(-1)['x-rune-fixture'], undefined);
  assert.equal(receivedHeaders.at(-1).authorization, undefined);

  const differentOrigin = await inspect('session-credentials-other-origin', [
    ...openSettings, ...requestCredentials, tap(2.25, 'close-sidebar'),
    tap(2.45, 'website'), { t: 2.58, type: 'key', name: 'a', cmd: true },
    paste(2.68, url.replace('127.0.0.1', 'localhost')), tap(2.88, 'workspace-tools'), tap(3.08, 'test'),
  ], 4.2, false, '1240x960');
  assert.ok(text(differentOrigin, 'Connection returned HTTP 200.'));
  assert.equal(receivedHeaders.at(-1).host, `localhost:${server.address().port}`);
  assert.equal(receivedHeaders.at(-1)['x-rune-fixture'], undefined);
  assert.equal(receivedHeaders.at(-1).authorization, undefined);

  const differentWorkspace = await inspect('session-credentials-other-workspace', [
    ...openSettings, ...requestCredentials,
    tap(2.25, 'close-sidebar'), tap(2.6, 'project-tab-1'),
    tap(3.2, 'workspace-tools'), tap(3.42, 'test'),
  ], 4.55, false, '1240x960');
  assert.ok(find(differentWorkspace, 'project-workspace-1'));
  assert.ok(text(differentWorkspace, 'Connection returned HTTP 200.'));
  assert.equal(receivedHeaders.at(-1)['x-rune-fixture'], undefined);
  assert.equal(receivedHeaders.at(-1).authorization, undefined);

  const rendering = await inspect('enable-javascript-rendering', [
    tap(.5, 'project-tab-1'), tap(1.05, 'workspace-tools'), tap(1.25, 'settings'),
    tap(1.47, 'rendering-mode'), { t: 1.65, type: 'menu-pick', id: 'webkit' },
    tap(1.87, 'save-crawl-settings'),
  ], 2.5, false);
  assert.ok(text(rendering, 'JavaScript (WebKit)'));
  assert.ok(text(rendering, 'Crawl settings saved.'));
  const javascriptCrawl = await inspect('start-saved-javascript-crawl', [
    tap(.7, 'website'), { t: .82, type: 'key', name: 'a', cmd: true },
    paste(.93, url.replace('/connection', '/javascript')), tap(1.13, 'start'),
  ], 14, false, '1100x760', 30_000);
  assert.ok(text(javascriptCrawl, 'Completed'));
  assert.ok(text(javascriptCrawl, 'Rendered child fixture'), 'The saved mode queues a URL discovered by JavaScript');
  console.log('PASS · Rune crawl settings enable and persist JavaScript rendering');

  const paused = await inspect('paused-crawl', [
    tap(.3, 'project-tab-0'),
    tap(.52, 'website'), { t: .62, type: 'key', name: 'a', cmd: true },
    paste(.72, url.replace('http://', '').replace('/connection', '/slow-crawl')),
    tap(.86, 'start'), tap(1.46, 'start'),
  ], 1.9, false);
  assert.ok(text(paused, 'Paused'));
  assert.ok(find(paused, 'resume') && find(paused, 'stop'));
  assert.equal(find(paused, 'start'), undefined, 'Paused crawls expose Resume and Stop');
  console.log('PASS · crawl preferences survive restart and session credentials stay scoped to their workspace and origin');

  const deleted = await inspect('delete-workspace-with-settings', [
    tap(.6, 'home-tab'), tap(.85, 'home-project-actions-0'),
    { t: 1.08, type: 'menu-pick', id: 'delete-workspace' },
    tap(1.34, 'confirm-delete-workspace'),
  ], 2.6, false);
  assert.ok(text(deleted, 'Deleted Connection fixture and its saved data.'));
  console.log('PASS · modal settings drawer, aligned crawl navigation, pause controls, inspector resizing, and workspace feedback');
} finally {
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
  await rm(work, { recursive: true, force: true });
}
