import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const work = await mkdtemp(join(tmpdir(), 'spidey-projects-'));
const app = process.argv[2] ?? fileURLToPath(new URL('../dist/Spidey.app/Contents/MacOS/spidey-desktop', import.meta.url));
const responses = new Map();
let release;
const handle = (request, response) => {
  if (request.url === '/robots.txt') {
    response.writeHead(200, { 'content-type': 'text/plain' });
    response.end('User-agent: *\nDisallow:\n');
    return;
  }
  if (request.url === '/alpha/child?source=seed') {
    response.writeHead(200, { 'content-type': 'text/html' });
    response.end('<title>Localhost child fixture</title>');
    return;
  }
  if (!['/alpha', '/beta'].includes(request.url)) {
    response.writeHead(404);
    response.end();
    return;
  }
  // Both requests must arrive before either crawl can finish.
  responses.set(request.url, response);
  if (responses.size === 2) {
    release = setTimeout(() => {
      for (const [path, page] of responses) {
        const name = path.slice(1);
        page.writeHead(200, { 'content-type': 'text/html' });
        const child = path === '/alpha' ? '<a href="/alpha/child?source=seed">Local page</a>' : '';
        page.end(`<title>${name} fixture</title><h1>${name} heading</h1>${child}`);
      }
    }, 1250);
  }
};
const servers = [createServer(handle).listen(0, '127.0.0.1'), createServer(handle).listen(0, '127.0.0.1')];
await Promise.all(servers.map(server => once(server, 'listening')));
const alpha = `http://localhost:${servers[0].address().port}`;
const beta = `http://127.0.0.1:${servers[1].address().port}`;

const tap = (t, key) => ({ t, type: 'tap', key });
const paste = (t, text) => ({ t, type: 'paste', text });
const pick = (t, id) => ({ t, type: 'menu-pick', id });
const readTree = async name => JSON.parse(await readFile(join(work, `${name}.tree`), 'utf8')).elements;
async function render(name, events, at, profile = work) {
  const actions = join(work, `${name}.json`);
  const tree = join(work, `${name}.tree`);
  await writeFile(actions, JSON.stringify(events));
  const windows = process.platform === 'win32';
  // Hosted Windows renders offscreen through software. Keep scripted frames within its budget.
  const frameRate = windows ? ['--fps', '20'] : [];
  await promisify(execFile)(app, ['--realtime', ...frameRate, '--script', actions, '--tree', tree, '--at', String(at)], {
    env: { ...process.env, SPIDER_DATA_DIR: profile },
    timeout: windows ? 90_000 : 20_000,
  });
  const elements = await readTree(name);
  return elements.flatMap(element => element.text === undefined ? [] : [element.text]);
}

try {
  const blankProfile = join(work, 'blank-profile');
  await mkdir(blankProfile);
  await render('fresh-workspace', [], .6, blankProfile);
  const freshLayout = await readTree('fresh-workspace');
  assert.ok(freshLayout.some(element => element.key === 'crawl-toolbar'));
  assert.ok(freshLayout.some(element => element.key === 'analysis-panel'));
  assert.ok(!freshLayout.some(element => element.key === 'project-website'));
  const site = freshLayout.find(element => element.key === 'website');
  const start = freshLayout.find(element => element.key === 'start');
  assert.ok(site.focused, 'First launch focuses the crawl URL field');
  assert.deepEqual(start.rect.filter((_, index) => index % 2), site.rect.filter((_, index) => index % 2), 'The crawl input and Start share their top and height');
  await render('invalid-website', [
    tap(.25, 'website'), paste(.45, '/invalid'), tap(.65, 'start'),
  ], .9, blankProfile);
  const invalid = await readTree('invalid-website');
  const error = invalid.find(element => element.text === 'Enter a valid website URL.');
  const errorStack = invalid.find(element => element.key === 'notifications');
  assert.ok(error && errorStack && error.path.startsWith(`${errorStack.path}/`), 'Crawl validation errors use the floating toast stack');
  assert.deepEqual(invalid.find(element => element.key === 'start').rect, start.rect);
  const previous = JSON.parse(await readFile(join(blankProfile, 'projects.json'), 'utf8'));
  const firstDraft = previous.last_project_id + 1;
  const waitForTab = (t, id) => ({ t, type: 'move', key: `project-tab-item-${id}`, wait_s: 10 });
  await render('unused-tabs', [
    waitForTab(.25, firstDraft), tap(.45, 'new-project-tab'),
    waitForTab(.7, firstDraft + 1), paste(.85, `${alpha}/unused`), tap(1.1, 'home-tab'),
    tap(1.35, 'project-website'), paste(1.55, `${alpha}/unused`), tap(1.8, 'open-website-submit'),
    waitForTab(2.05, firstDraft + 2), tap(2.25, 'home-tab'),
  ], 2.6, blankProfile);
  const unusedLayout = await readTree('unused-tabs');
  const saveError = unusedLayout.find(element => element.text?.includes('Could not save projects.'));
  assert.ok(!saveError, saveError?.text);
  assert.ok(unusedLayout.some(element => element.key === 'home-projects'));
  assert.ok(!unusedLayout.some(element => /^home-project-\d+$/.test(element.key ?? '')));
  const unusedRegistry = JSON.parse(await readFile(join(blankProfile, 'projects.json'), 'utf8'));
  assert.deepEqual(unusedRegistry.projects, []);
  assert.deepEqual(unusedRegistry.tabs, []);
  assert.equal(unusedRegistry.active, null);
  assert.equal(unusedRegistry.draft_projects.length, 3);
  for (const draft of unusedRegistry.draft_projects) {
    await assert.rejects(stat(join(blankProfile, 'projects', String(draft.id))), { code:'ENOENT' });
  }
  await render('discarded-tabs', [], .7, blankProfile);
  const discarded = JSON.parse(await readFile(join(blankProfile, 'projects.json'), 'utf8'));
  assert.deepEqual(discarded.projects, []);
  assert.equal(discarded.draft_projects.length, 1);
  for (const draft of unusedRegistry.draft_projects) {
    await assert.rejects(stat(join(blankProfile, 'projects', String(draft.id))), { code:'ENOENT' });
  }
  console.log('PASS · unused tabs stay out of Home and are discarded on relaunch');
  const legacyProfile = join(work, 'legacy-profile');
  await mkdir(legacyProfile);
  const legacy = new DatabaseSync(join(legacyProfile, 'spider.sqlite'));
  try {
    const schema = await readFile(new URL('../../../migrations/0001_initial.sql', import.meta.url), 'utf8');
    legacy.exec(schema);
  } finally {
    legacy.close();
  }
  const legacyRegistry = JSON.stringify({
    version: 1, active: 0, tabs: [0], projects: [{ id: 0, name: 'Default workspace', website: '' }],
  });
  const legacyRegistryPath = join(legacyProfile, 'projects.json');
  await writeFile(legacyRegistryPath, legacyRegistry);
  const emptyLegacy = await render('empty-legacy-workspace', [], .65, legacyProfile);
  assert.ok(!emptyLegacy.includes('Default workspace') && !emptyLegacy.includes('Saved workspace'));
  assert.ok((await readTree('empty-legacy-workspace')).some(element => element.key === 'crawl-toolbar'));
  await writeFile(legacyRegistryPath, legacyRegistry);
  const viewsPath = join(legacyProfile, 'spider.views.json');
  await writeFile(viewsPath, JSON.stringify([{ id: 'legacy-view', name: 'Legacy view', view: {} }]));
  const savedOnly = await render('legacy-saved-views', [], .55, legacyProfile);
  assert.ok(savedOnly.includes('Saved workspace'), 'Saved views can still be accessed without a crawl');
  await rm(viewsPath);
  const home = await render('parallel', [
    tap(.25, 'website'), paste(.45, `${new URL(alpha).host}/alpha`), tap(.75, 'start'),
    tap(2.25, 'new-project-tab'), paste(2.58, `${beta}/beta`), tap(4, 'start'),
    tap(4.37, 'project-close-2'), tap(4.67, 'home-tab'),
  ], 6.4);
  assert.equal(responses.size, 2, 'The projects must crawl concurrently');
  assert.ok(home.includes(new URL(alpha).host), "Home lists the first site");
  assert.ok(home.includes(new URL(beta).host), "Home lists the closed second site");
  assert.equal(home.filter(label => label === "Completed").length, 2, 'Home tracks both crawls including the closed tab');
  const {elements: homeLayout} = JSON.parse(await readFile(join(work, 'parallel.tree'), 'utf8'));
  const bounds = key => homeLayout.find(element => element.key === key).rect;
  for (const id of [1, 2]) {
    assert.equal(bounds('home-workspace-heading')[0], bounds(`home-workspace-name-${id}`)[0]);
    assert.equal(bounds('home-status-heading')[0], bounds(`home-crawl-status-${id}`)[0]);
  }

  const registry = JSON.parse(await readFile(join(work, 'projects.json'), 'utf8'));
  assert.deepEqual(registry.tabs, [1]);
  assert.equal(registry.active, null);
  for (const [id, name, site] of [[1, 'alpha', alpha], [2, 'beta', beta]]) {
    const database = new DatabaseSync(join(work, 'projects', String(id), 'spider.sqlite'), { readOnly: true });
    try {
      assert.deepEqual(database.prepare('SELECT seed_url,state FROM crawls').all().map(row => ({...row})), [
        { seed_url: `${site}/${name}`, state: 'completed' },
      ]);
      assert.deepEqual(database.prepare('SELECT title FROM page_metadata ORDER BY title').all().map(row => row.title),
        name === 'alpha' ? ['Localhost child fixture', 'alpha fixture'] : ['beta fixture']);
      if (name === 'alpha') {
        const child = database.prepare('SELECT normalized_url FROM urls WHERE depth = 1').get();
        assert.equal(child.normalized_url, `${alpha}/alpha/child?source=seed`);
      }
    } finally {
      database.close();
    }
  }
  const reopened = await render('reopened', [
    tap(.25, 'project-website'), paste(.45, `${beta}/next-crawl`),
    {t:.65, type:'key', name:'Enter'}, tap(1.65, 'analysis-group'), tap(1.88, 'group-1'),
  ], 2.7);
  assert.ok(reopened.includes("beta fixture"), "Beta reload shows its stored title");
  assert.ok(!reopened.includes("alpha fixture"), "Beta reload is isolated from Alpha");
  const reopenedRegistry = JSON.parse(await readFile(join(work, 'projects.json'), 'utf8'));
  assert.equal(reopenedRegistry.active, 2);
  assert.equal(reopenedRegistry.projects.length, 2);
  assert.equal(reopenedRegistry.projects.find(project => project.id === 2).website, `${beta}/next-crawl`);
  const reopenedLayout = await readTree('reopened');
  const homeTab = reopenedLayout.find(element => element.key === 'home-tab');
  const openTabs = [1, 2].map(id => reopenedLayout.find(element => element.key === `project-tab-${id}`));
  assert.ok(homeTab && openTabs.every(tab => tab && homeTab.rect[0] < tab.rect[0]));
  assert.ok(!reopenedLayout.some(element => element.key === 'new-tab'));
  console.log('PASS · first launch opens Crawl, the first crawl names its workspace, and later projects stay isolated');

  const temporaryRegistry = join(work, '.projects.json.tmp');
  await mkdir(temporaryRegistry);
  const rejected = await render('registry-write-failure', [
    tap(.3, 'home-tab'), tap(.55, 'project-website'), paste(.75, 'https://third.example/'),
    tap(1, 'open-website-submit'),
  ], 1.65);
  assert.ok(rejected.some(label => label.includes('Could not save projects.')), 'Home reports a failed project save');
  await assert.rejects(stat(join(work, 'projects', '3')), { code: 'ENOENT' });
  assert.deepEqual(JSON.parse(await readFile(join(work, 'projects.json'), 'utf8')), reopenedRegistry);

  await rm(temporaryRegistry, { recursive: true });
  await render('registry-write-retry', [
    tap(.3, 'home-tab'), tap(.55, 'project-website'), paste(.75, 'https://third.example/'),
    tap(1, 'open-website-submit'),
    tap(1.4, 'workspace-tools'), tap(1.65, 'settings'), tap(2, 'save-crawl-settings'),
  ], 2.55);
  const retriedRegistry = JSON.parse(await readFile(join(work, 'projects.json'), 'utf8'));
  assert.equal(retriedRegistry.active, 3);
  assert.equal(retriedRegistry.projects.find(project => project.id === 3).website, 'https://third.example/');
  console.log('PASS · a failed project save creates no orphan database and can be retried');

  const alphaDbPath = join(work, 'projects', '1', 'spider.sqlite');
  const betaDbPath = join(work, 'projects', '2', 'spider.sqlite');
  const cachedIcon = join(work, 'favicons', '1.icon');
  await mkdir(join(work, 'favicons'), {recursive:true});
  const png = await readFile(new URL('../assets/app-icon.png', import.meta.url));
  await writeFile(cachedIcon, Buffer.concat([Buffer.from(`${alpha}\n`), png]));
  const cleared = await render('home-clear-crawl', [
    tap(.35, 'home-tab'), tap(.7, 'home-project-actions-1'),
    {t:.92,type:'menu-pick',id:'clear-crawls'}, tap(1.22,'cancel-home-cleanup'),
    tap(1.58,'home-project-actions-1'), {t:1.83,type:'menu-pick',id:'clear-crawls'},
    tap(2.1,'confirm-home-cleanup'),
  ], 3.8);
  assert.ok(cleared.some(label => label.includes('Cleared crawl data and cache for')));
  await assert.rejects(stat(cachedIcon), {code:'ENOENT'});
  for (const [file, count] of [[alphaDbPath,0],[betaDbPath,1]]) {
    const database = new DatabaseSync(file, {readOnly:true});
    try {
      for (const table of ['crawls','urls','fetches','page_metadata']) {
        assert.equal(database.prepare(`SELECT COUNT(*) AS count FROM ${table}`).get().count, count);
      }
    } finally { database.close(); }
  }
  console.log('PASS · Home confirms project cleanup, clears its favicon cache, and leaves other projects intact');
  const cleaning = await readTree('home-clear-crawl');
  const notice = cleaning.find(element => element.text?.includes('Cleared crawl data and cache for'));
  const notifications = cleaning.find(element => element.key === 'notifications');
  assert.ok(notice.path.startsWith(`${notifications.path}/`), 'Cleanup feedback is a floating toast');

  await render('home-before-remove', [], .6);
  await render('home-cleanup-dialog', [tap(.3, 'home-project-actions-2'), pick(.55, 'clear-crawls')], .8);
  const cleanDialog = await readTree('home-cleanup-dialog');
  const cleanHome = await readTree('home-before-remove');
  assert.ok(cleanDialog.some(element => element.role === 'dialog' && element.label === 'Clear crawl data?'));
  const box = (tree, key) => tree.find(element => element.key === key).rect;
  assert.deepEqual(box(cleanDialog, 'home-projects'), box(cleanHome, 'home-projects'));

  const betaDatabase = new DatabaseSync(betaDbPath, {readOnly:true});
  const crawlId = betaDatabase.prepare('SELECT id FROM crawls').get().id;
  betaDatabase.close();
  const removed = await render('delete-history-entry', [
    tap(.42, 'home-project-2'), tap(1.1, 'workspace-tools'), tap(1.34, 'history'),
    tap(1.65, `remove-crawl-${crawlId}`), tap(1.95, 'confirm-delete-crawl'),
  ], 3.4);
  assert.ok(removed.includes('No saved crawls.'));
  assert.ok(removed.includes('Crawl deleted.'));
  console.log('PASS · Crawl history removes a selected crawl after confirmation');
  const savedCrawl = new DatabaseSync(betaDbPath);
  try {
    savedCrawl.prepare("INSERT INTO crawls (id, project_id, state, seed_url) VALUES ('saved-for-delete', 'default', 'completed', ?)").run(`${beta}/beta`);
  } finally { savedCrawl.close(); }
  const betaIcon = join(work, 'favicons', '2.icon');
  await writeFile(betaIcon, Buffer.concat([Buffer.from(`${beta}\n`), png]));
  await writeFile(join(work, 'projects', '2', 'spider.views.json'), '[]');

  const deleteEvents = [tap(.3, 'home-tab'), tap(.55, 'home-project-actions-2'), pick(.8, 'delete-workspace')];
  await render('home-delete-dialog', deleteEvents, 1.05);
  const deleteDialog = await readTree('home-delete-dialog');
  assert.ok(deleteDialog.some(element => element.role === 'dialog' && element.label === 'Delete workspace?'));
  assert.deepEqual(box(deleteDialog, 'home-projects'), box(cleanHome, 'home-projects'));
  await stat(betaDbPath);
  await render('home-delete-cancelled', [...deleteEvents, tap(1.1, 'cancel-delete-workspace')], 1.45);
  assert.ok((await readTree('home-delete-cancelled')).some(element => element.key === 'home-project-2'));
  await stat(betaDbPath);

  await mkdir(temporaryRegistry);
  const homeDelete = [tap(.3, 'home-project-actions-2'), pick(.55, 'delete-workspace'),
    tap(.85, 'confirm-delete-workspace')];
  await render('home-delete-save-failed', homeDelete, 1.2);
  const failedDelete = await readTree('home-delete-save-failed');
  assert.ok(failedDelete.some(element => element.key === 'storage-toast'));
  assert.ok(failedDelete.some(element => element.key === 'home-project-2'));
  await stat(betaDbPath);
  await rm(temporaryRegistry, { recursive: true });

  await render('home-deleted', [
    tap(.35, 'home-project-2'), tap(.92, 'home-tab'), tap(1.17, 'home-project-actions-2'),
    pick(1.4, 'delete-workspace'), tap(1.7, 'confirm-delete-workspace'),
  ], 2.65);
  const deletedHome = await readTree('home-deleted');
  assert.ok(!deletedHome.some(element => element.key === 'home-project-2' || element.key === 'project-tab-2'));
  const deletionNotice = deletedHome.find(element => element.text === `Deleted ${new URL(beta).host} and its saved data.`);
  const deletionStack = deletedHome.find(element => element.key === 'notifications');
  assert.ok(deletionNotice && deletionStack && deletionNotice.path.startsWith(`${deletionStack.path}/`));
  assert.deepEqual(box(deletedHome, 'home-projects').slice(0, 3), box(cleanHome, 'home-projects').slice(0, 3));
  await assert.rejects(stat(join(work, 'projects', '2')), { code: 'ENOENT' });
  await assert.rejects(stat(betaIcon), { code: 'ENOENT' });
  await stat(alphaDbPath);
  const registryPath = join(work, 'projects.json');
  const afterDeletion = JSON.parse(await readFile(registryPath, 'utf8'));
  assert.deepEqual(afterDeletion.projects.map(project => project.id), [1, 3]);
  assert.ok(!afterDeletion.tabs.includes(2));
  assert.equal(afterDeletion.deleting_projects, undefined);

  // Simulate a restart between committing a deletion and removing its files.
  const thirdDirectory = join(work, 'projects', '3');
  await stat(thirdDirectory);
  await writeFile(registryPath, JSON.stringify({
    ...afterDeletion,
    projects: afterDeletion.projects.filter(project => project.id !== 3),
    tabs: afterDeletion.tabs.filter(id => id !== 3),
    deleting_projects: { 3: 'third.example' },
  }));
  const recovered = await render('finish-pending-deletion', [], 1.2);
  assert.ok(recovered.includes('Deleted third.example and its saved data.'));
  await assert.rejects(stat(thirdDirectory), { code: 'ENOENT' });
  await render('recreate-deleted-workspace', [
    tap(.3, 'project-website'), paste(.55, `${beta}/beta`), tap(.8, 'open-website-submit'),
    tap(1.2, 'workspace-tools'), tap(1.45, 'settings'), tap(1.8, 'save-crawl-settings'),
  ], 2.35);
  const recreated = JSON.parse(await readFile(registryPath, 'utf8'));
  assert.equal(recreated.active, 4, 'A new workspace cannot reuse a permanently deleted ID');
  assert.deepEqual(recreated.projects.map(project => project.id), [1, 4]);
  assert.equal(recreated.deleting_projects, undefined);
  console.log('PASS · confirmed workspace deletion removes saved data, cache, and tab, and recovers after restart');

  const emptyProfile = join(work, 'empty-profile');
  await mkdir(emptyProfile);
  const emptyRegistry = join(emptyProfile, 'projects.json');
  await writeFile(emptyRegistry, JSON.stringify({
    version: 1, active: null, tabs: [], projects: [], last_project_id: 7,
  }));
  await render('empty-profile', [], .7, emptyProfile);
  const emptyLayout = await readTree('empty-profile');
  assert.ok(emptyLayout.some(element => element.key === 'project-workspace-8'));
  assert.ok(emptyLayout.find(element => element.key === 'website')?.focused);
  assert.ok(!emptyLayout.some(element => element.key === 'project-website'));

  await render('save-workspace-settings', [
    tap(.6, 'workspace-tools'), tap(.85, 'settings'), tap(1.2, 'save-crawl-settings'),
  ], 1.6, emptyProfile);
  const savedWorkspace = JSON.parse(await readFile(emptyRegistry, 'utf8'));
  assert.equal(savedWorkspace.projects.length, 1);
  const [{ id: savedId }] = savedWorkspace.projects;
  assert.equal(savedWorkspace.active, savedId);
  assert.equal(savedWorkspace.draft_projects, undefined);

  await render('delete-last-workspace', [
    tap(.6, 'home-tab'), tap(.85, `home-project-actions-${savedId}`),
    pick(1.08, 'delete-workspace'), tap(1.34, 'confirm-delete-workspace'),
  ], 2.8, emptyProfile);
  const afterLastDeletion = await readTree('delete-last-workspace');
  assert.ok(afterLastDeletion.some(element => element.key === `project-workspace-${savedId + 1}`));
  assert.ok(afterLastDeletion.find(element => element.key === 'website')?.focused);
  assert.ok(!afterLastDeletion.some(element => element.key === 'project-website'));
  const replacement = JSON.parse(await readFile(emptyRegistry, 'utf8'));
  assert.deepEqual(replacement.projects, []);
  assert.deepEqual(replacement.draft_projects.map(project => project.id), [savedId + 1]);
  assert.equal(replacement.active, null);
  assert.equal(replacement.deleting_projects, undefined);
  await assert.rejects(stat(join(emptyProfile, 'projects', String(savedId))), { code:'ENOENT' });
  console.log('PASS · an empty profile or deletion of the last workspace opens Crawl without reusing project IDs');

  await render('new-tab-shortcut', [
    tap(.35, 'website'), paste(.55, 'https://draft.example/'),
    { t:.75, type:'key', name:'t', cmd:true },
  ], 1.45, emptyProfile);
  const shortcutLayout = await readTree('new-tab-shortcut');
  assert.ok(shortcutLayout.some(element => element.key === `project-workspace-${savedId + 3}`));
  assert.ok(shortcutLayout.some(element => element.key === `project-tab-${savedId + 2}`));
  assert.ok(shortcutLayout.find(element => element.key === 'website')?.focused);
  assert.equal(shortcutLayout.find(element => element.key === 'website')?.text,
    afterLastDeletion.find(element => element.key === 'website')?.text);
  assert.ok(!shortcutLayout.some(element => element.key === 'project-website'));
  console.log('PASS · the New tab button and Command-T open Crawl with a blank, focused URL field');
} finally {
  clearTimeout(release);
  await Promise.all(servers.map(server => {
    server.closeAllConnections();
    return new Promise(resolve => server.close(resolve));
  }));
  await rm(work, { recursive: true, force: true });
}
