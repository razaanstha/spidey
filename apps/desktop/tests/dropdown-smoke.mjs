import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const app = fileURLToPath(new URL('../dist/Spidey.app/Contents/MacOS/spidey-desktop', import.meta.url));
const work = await mkdtemp(join(tmpdir(), 'spidey-dropdowns-'));
const tap = (t, key) => ({ t, type: 'tap', key });
const key = (t, name) => ({ t, type: 'key', name });
const edge = ([x, y, width, height]) => [x + width, y + height];

async function inspect(name, events = []) {
  const tree = join(work, `${name}.tree.json`);
  const script = join(work, `${name}.json`);
  await writeFile(script, JSON.stringify(events));
  await promisify(execFile)(app, [
    '--scene', 'inspector', '--size', '780x570', '--at', '1.15', '--tree', tree, '--script', script,
  ], { env: { ...process.env, SPIDER_DATA_DIR: work }, timeout: 12_000 });
  const { elements } = JSON.parse(await readFile(tree, 'utf8'));
  return Object.fromEntries(elements.filter(({ key }) => key).map(element => [element.key, element]));
}

try {
  const start = await inspect('closed');
  const [panelX, panelY, panelWidth] = start['analysis-panel'].rect;
  for (const key of ['analysis-navigation', 'result-navigation']) {
    const [x, , width] = start[key].rect;
    assert.deepEqual([x - panelX, panelWidth - width], [1, 2], `${key} stays inside the panel border`);
  }
  assert.equal(start['analysis-navigation'].rect[1] - panelY, 1);
  assert.equal(start['tab-internal'].borderColor, undefined, 'The active Crawl tab has no underline');
  assert.notEqual(start['tab-internal'].fill, start['tab-issues'].fill,
    'The active Crawl tab keeps its selected background');
  const analysis = await inspect('analysis-open', [tap(.3, 'analysis-group')]);
  assert.equal(analysis['analysis-group'].expanded, true);
  assert.equal(analysis['group-menu'].role, 'menu');
  assert.equal(analysis['group-menu'].radius, 0);
  assert.equal(analysis['group-0'].focused, true);
  assert.ok(analysis['group-menu'].rect[1] >= analysis['analysis-group'].rect[1] + analysis['analysis-group'].rect[3]);
  assert.deepEqual(analysis['table-rows'].rect, start['table-rows'].rect, 'Opening a menu leaves the virtual table in place');

  const groupPicked = await inspect('analysis-keyboard', [tap(.3, 'analysis-group'), key(.6, 'Down'), key(.8, 'Enter')]);
  assert.equal(groupPicked['analysis-group'].label, 'Metadata');
  assert.equal(groupPicked['analysis-group'].expanded, false);
  assert.equal(groupPicked['analysis-group'].focused, true);

  const filterPicked = await inspect('filter-pick', [tap(.3, 'result-filter'), tap(.65, 'filter-HTML')]);
  assert.equal(filterPicked['result-filter'].label, 'HTML');
  assert.equal(filterPicked['result-filter'].expanded, false);

  const columns = await inspect('columns-multiselect', [
    tap(.3, 'columns'), tap(.54, 'column-Content'), tap(.82, 'column-Status Code'),
  ]);
  assert.equal(columns.columns.expanded, true);
  assert.equal(columns['column-Content'].role, 'menuitemcheckbox');
  assert.equal(columns['sort-Content'], undefined);
  assert.equal(columns['sort-Status Code'], undefined);

  const escaped = await inspect('filter-escape', [tap(.3, 'result-filter'), key(.7, 'Escape')]);
  assert.equal(escaped['result-filter'].expanded, false);
  assert.equal(escaped['result-filter'].focused, true);
  assert.ok(escaped.inspector, 'Escape dismisses the menu while keeping the inspector open');

  const outside = await inspect('columns-outside', [
    tap(.3, 'columns'), { t: .7, type: 'tap', x: 16, y: 500 },
  ]);
  assert.equal(outside.columns.expanded, false);
  assert.equal(outside['column-picker'], undefined);

  const openTools = [tap(.12, 'workspace-tools')];
  const settings = await inspect('narrow-settings', [
    tap(.32, 'workspace-tools'), tap(.52, 'settings'),
  ]);
  const [settingsX, , settingsWidth] = settings['sidebar-scroll'].rect;
  const robots = settings['robots-mode'].rect;
  const agent = settings['crawler-user-agent'].rect;
  assert.deepEqual([agent[0], agent[2], agent[3]], [robots[0], robots[2], robots[3]]);
  assert.equal(robots[3], 32);
  assert.ok(robots[0] > settingsX && edge(robots)[0] < settingsX + settingsWidth);

  const customFilters = await inspect('narrow-filter-editor', [
    tap(.12, 'tab-issues'), tap(.32, 'filters-trigger'), tap(.52, 'add-filter'),
  ]);
  const filterControl = prefix => Object.values(customFilters).find(({ key }) => key.startsWith(prefix)).rect;
  const field = filterControl('draft-field-');
  const operator = filterControl('draft-operator-');
  const value = filterControl('draft-value-');
  const remove = filterControl('remove-draft-');
  assert.deepEqual([field[1], field[2], field[3]], [operator[1], operator[2], operator[3]]);
  assert.deepEqual([value[1], value[2], value[3]], [operator[1], operator[2], operator[3]]);
  assert.deepEqual([remove[1], remove[3]], [field[1], 32]);
  assert.ok(edge(remove)[0] < edge(customFilters['filter-popover'].rect)[0]);

  const savedViews = await inspect('narrow-saved-views', [
    tap(.12, 'view-trigger'), tap(.32, 'saved-disclosure'),
  ]);
  assert.equal(savedViews['saved-view-name'].rect[3], savedViews['save-current-view'].rect[3],
    'The saved view name matches the save button height');

  const ruleEvents = [...openTools, tap(.32, 'custom-search'), tap(.52, 'rule-add')];
  const ruleEditor = await inspect('narrow-search-rule', ruleEvents);
  for (const element of ['rule-name', 'rule-expression']) {
    assert.equal(ruleEditor[element].rect[3], ruleEditor['rule-method'].rect[3],
      `${element} matches the method selector height`);
  }
  const previewEvents = [...ruleEvents, tap(.75, 'rule-preview-toggle')];
  const preview = await inspect('narrow-preview', previewEvents);
  const scrolled = await inspect('narrow-preview-scrolled', [...previewEvents,
    { t: .91, type: 'scroll', x: 645, y: 240, dy: 360, dur: .18 }]);
  for (const element of ['workspace-dialog-header', 'workspace-dialog-actions', 'rules-close', 'rule-save']) {
    assert.deepEqual(preview[element].rect, scrolled[element].rect, `${element} stays fixed while the body scrolls`);
  }
  assert.notEqual(preview['rule-method'].rect[1], scrolled['rule-method'].rect[1]);
  const body = preview['workspace-dialog-body'].rect;
  assert.ok(edge(preview['rule-preview'].rect)[1] <= edge(body)[1]);
  assert.ok(edge(body)[1] <= preview['workspace-dialog-actions'].rect[1]);
  assert.equal(preview['rule-expectation'].rect[2], preview['rule-scope'].rect[2]);
  for (const element of ['rule-expectation', 'rule-scope', 'rule-preview-source', 'rule-preview', 'rule-save']) {
    assert.equal(preview[element].rect[3], 32, `${element} uses the shared form control height`);
  }
  const closedEditor = await inspect('narrow-close', [...previewEvents, tap(.98, 'rules-close')]);
  assert.equal(closedEditor['workspace-dialog'], undefined);

  const restoreEvents = [...openTools, tap(.32, 'workspace-restore'),
    { t: .52, type: 'file-dialog', path: join(work, 'fixture.spider.ndjson') }];
  const restore = await inspect('narrow-restore', restoreEvents);
  assert.equal(restore['workspace-dialog'].label, 'Restore workspace');
  assert.equal(restore['workspace-dialog-header'].rect[3], preview['workspace-dialog-header'].rect[3]);
  assert.equal(restore['restore-confirm'].rect[3], preview['rule-save'].rect[3]);
  assert.ok(edge(restore['workspace-dialog'].rect)[1] < 570);
  const closedRestore = await inspect('restore-close', [...restoreEvents, tap(.78, 'restore-close')]);
  assert.equal(closedRestore['workspace-dialog'], undefined);
  console.log('PASS · anchored menus, keyboard focus, and consistent narrow-window forms and dialogs');
} finally {
  await rm(work, { recursive: true, force: true });
}
