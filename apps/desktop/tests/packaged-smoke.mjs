import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createInterface } from 'node:readline';
import { setTimeout as wait } from 'node:timers/promises';
import { join } from 'node:path';
import { createServer } from 'node:http';
import { createServer as createHttpsServer } from 'node:https';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { DatabaseSync } from 'node:sqlite';
import { restoreWorkspace, workspaceArchive } from './fixtures/browser-workspace-archive.ts';
import migrations from './fixtures/browser-migrations.json' with { type: 'json' };
import schema from '../../../migrations/schema-version.json' with { type: 'json' };

let secondHeading = "Second page";
const scopedRequests = [];
const redirectedRequests = [];
const javascriptRequests = [];
const redirectedFixture = createServer((request, response) => {
  redirectedRequests.push(request.headers);
  response.writeHead(200, { 'content-type': 'text/html' }).end('<title>Redirect destination</title>');
}).listen(0, '127.0.0.1');
await once(redirectedFixture, 'listening');

function serveFixture() {
  return createServer((req, res) => {
    if (req.url.startsWith('/js-')) javascriptRequests.push(req.url);
    switch (req.url) {
      case '/robots.txt':
        res.writeHead(200, { 'content-type': 'text/plain' });
        return res.end('User-agent: *\nDisallow: /blocked\nDisallow: /js-blocked\n');
      case '/js-seed':
        return res.writeHead(200, { 'content-type': 'text/html' }).end(
          '<!doctype html><title>Original</title><link rel="canonical" href="/js-seed"><body><a id="raw" href="/js-raw">Raw only</a><script src="/js-app.js"></script></body>',
        );
      case '/js-app.js':
        return res.writeHead(200, { 'content-type': 'text/javascript' }).end(`
          addEventListener('load', async () => {
            const title = await fetch('/js-data').then(response => response.text());
            document.title = title;
            document.querySelector('[rel=canonical]').href = '/js-child';
            document.querySelector('#raw').remove();
            document.body.insertAdjacentHTML('beforeend', '<h1>Rendered heading</h1><a href="/js-child">Child</a><a href="/js-blocked">Blocked</a>');
          });
        `);
      case '/js-data':
        return res.writeHead(200, { 'content-type': 'text/plain' }).end('Rendered title');
      case '/js-child':
        return res.writeHead(200, { 'content-type': 'text/html' }).end(
          '<!doctype html><title>Child</title><body><script>window.setTimeout(() => document.body.insertAdjacentHTML("beforeend", \'<a href="/js-grandchild">Grandchild</a>\'), 100)</script></body>',
        );
      case '/js-raw':
        return res.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': "script-src 'none'" }).end(
          '<!doctype html><title>Raw-only link</title><script>document.title = "Blocked script"</script>',
        );
      case '/js-grandchild':
        return res.writeHead(200, { 'content-type': 'text/html' }).end('<!doctype html><title>Grandchild</title>');
      case '/js-large':
        return res.writeHead(200, { 'content-type': 'text/html' }).end(
          '<!doctype html><title>Large original page</title><!--' + ' '.repeat(4 * 1024 * 1024) + '-->',
        );
      case '/redirect':
        res.writeHead(302, { location: '/second', 'set-cookie': 'redirect_session=fixture; HttpOnly; SameSite=Lax' });
        return res.end();
      case '/scoped':
        scopedRequests.push(req.headers);
        return setTimeout(() => res.writeHead(302, {location:`http://127.0.0.1:${redirectedFixture.address().port}/destination`}).end(), 300);
      case '/second':
        res.writeHead(200, { 'content-type': 'text/html', link: '</second>; rel="canonical"' });
        return res.end(`<title>Second</title><h1>${secondHeading}</h1><h2>Native heading</h2>`);
      case '/missing-title':
        res.writeHead(200, { 'content-type': 'text/html' });
        return res.end('<h1>No title</h1>');
      case '/not-found':
        res.writeHead(404, { 'content-type': 'text/html' });
        return res.end('<title>Missing</title>');
      default:
        res.writeHead(200, { 'content-type': 'text/html' });
        return res.end('<title>Spidey fixture</title><h1>Home</h1><a href="/redirect">Redirect</a><a href="/missing-title">Missing title</a><a href="/not-found">Broken link</a><a href="/blocked">Blocked</a><a href="https://example.org/">External</a>');
    }
  });
}


const fixture = serveFixture().listen(0, '127.0.0.1');
await once(fixture, 'listening');
const seed = `http://127.0.0.1:${fixture.address().port}/`;
const data = await mkdtemp(join(tmpdir(), 'spidey-mcp-proof-'));
const database = join(data, 'spider.sqlite');
const binary = process.argv[2] ?? fileURLToPath(new URL('../dist/Spidey.app/Contents/MacOS/spider-native', import.meta.url));
const children = [];
function link(args, envelope) {
  const proc = spawn(binary, args, { stdio: ['pipe', 'pipe', 'inherit'] });
  children.push(proc);
  const exit = once(proc, 'exit');
  const replies = new Map();
  createInterface({ input: proc.stdout }).on('line', line => {
    const response = JSON.parse(line);
    const request = response.requestId ?? response.id;
    if (request !== undefined && request !== null) replies.get(String(request))?.(response);
  });
  let sequence = 0;
  return {
    proc, exit,
    async call(method, payload = {}) {
      const id = String(++sequence);
      const reply = await new Promise((resolve, reject) => {
        const timeout = setTimeout(() => { replies.delete(id); reject(new Error(`Timed out: ${method}`)); }, 7000);
        replies.set(id, value => { clearTimeout(timeout); replies.delete(id); resolve(value); });
        proc.stdin.write(JSON.stringify(envelope(id, method, payload)) + '\n');
      });
      assert.notEqual(reply.event, 'runtime.error', JSON.stringify(reply));
      assert.equal(reply.error, undefined, JSON.stringify(reply));
      return reply.payload ?? reply.result;
    }
  };
}
const writer = () => link(['--database', database], (requestId, command, payload) =>
  ({ version:'spider.desktop.v13', requestId, command, payload }));
let native = writer();
let httpsFixture;
const mcpEnvelope = (id, method, params) => ({ jsonrpc:'2.0', id, method, params });
const mcp = link(['--mcp', '--database', database], mcpEnvelope);
const codeMode = link(['--mcp', '--code-mode', '--database', database], mcpEnvelope);
const callTool = async (name, args = {}) => {
  const result = await mcp.call('tools/call', { name, arguments:args });
  assert.equal(result.isError, undefined, JSON.stringify(result));
  return JSON.parse(result.content[0].text);
};
try {
  await native.call('runtime.initialize');
  const sample = await readFile(new URL('../../../packages/workspace/custom-rule-sample.html', import.meta.url), 'utf8');
  for (const [rule, expected] of [
    [{ kind:'extraction', method:'css', expression:'h1' }, 'Sample product'],
    [{ kind:'extraction', method:'xpath', expression:'//a/@href' }, '/author'],
    [{ kind:'extraction', method:'regex', expression:'>([0-9]+\\.[0-9]+)<' }, '29.00'],
    [{ kind:'extraction', method:'css', expression:'[rel=author]', output:'attribute', attribute:'href' }, '/author'],
  ]) {
    const preview = await native.call('custom.preview',{rule,sample});
    assert.equal(preview.error,null);
    assert.equal(preview.value,expected);
    assert.equal(preview.matchCount,1);
  }
  const preview = await native.call('custom.preview',{ rule:{
    kind:'search',method:'text',expression:'Sold out',scope:'text',expectation:'does_not_contain',
  },sample });
  assert.equal(preview.matchCount,0);
  assert.equal(preview.matched,true);
  await native.call('custom.extractor_create', {name:'Heading ≤ 80',method:'css',expression:'h1'});
  await native.call('custom.search_rule_create', {name:'Stock',method:'text',expression:'Home',scope:'text',expectation:'contains'});
  const { crawlId } = await native.call('crawl.start', { seedUrl:seed });
  await native.call('custom.extractor_create', {name:'Heading ≤ 80 copy',method:'css',expression:'h1'});
  const init = await mcp.call('initialize', { protocolVersion:'2025-11-25', capabilities:{}, clientInfo:{name:'verify',version:'1'} });
  assert.equal(init.protocolVersion, '2025-11-25');
  mcp.proc.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
  assert.equal((await mcp.call('tools/list')).tools.length, 4);
  for (let attempt = 0; ; attempt++) {
    const { crawl } = await callTool('spidey_get_status');
    assert.equal(crawl.crawlId, crawlId);
    if (crawl.state === 'completed') break;
    assert.ok(attempt < 90, JSON.stringify(crawl));
    await wait(100);
  }

  const crawlChoices = await native.call('custom.preview_crawls');
  assert.deepEqual(crawlChoices.rows.map(row => row.id), [crawlId]);
  const pageChoices = await native.call('custom.preview_pages', {crawlId, search:'/second'});
  assert.ok(pageChoices.rows.length > 0 && pageChoices.rows.every(row => row.finalUrl === `${seed}second`));
  secondHeading = 'Updated since crawl';
  const pageRule = {kind:'extraction', method:'css', expression:'h1'};
  const live = await native.call('custom.preview_page',{crawlId,urlId:pageChoices.rows[0].id,rule:pageRule});
  assert.equal(live.value,'Updated since crawl');
  const searchPreview = await native.call('custom.preview_page',{crawlId,urlId:pageChoices.rows[0].id,
    rule:{kind:'search',method:'text',expression:'Updated since crawl',scope:'text',expectation:'contains'}});
  assert.equal(searchPreview.matchCount,1);
  assert.equal(searchPreview.matched,true);
  await assert.rejects(native.call('custom.preview_page',{crawlId,urlId:'unavailable',rule:pageRule}), /Choose an HTML page/);
  const untouched = await native.call('views.page', {crawlId,view:'custom-extraction',filter:'Heading ≤ 80'});
  assert.ok(untouched.rows.some(row => row['Heading ≤ 80'] === 'Second page'));
  assert.ok(!untouched.rows.some(row => row['Heading ≤ 80'] === 'Updated since crawl'));

  const shared = JSON.parse(await readFile(new URL('../../../packages/workspace/native-catalog.generated.json', import.meta.url), 'utf8'));
  let filtersChecked = 0;
  for (const [view, definition] of Object.entries(shared.tabs)) {
    if (definition.requirement) continue;
    for (const {label: filter} of definition.filters) {
      await native.call('views.page', {crawlId, view, filter});
      filtersChecked++;
    }
  }
  console.log(`PASS · ${filtersChecked} shared native analysis filters execute`);
  const catalog = await native.call('views.page', {
    crawlId, view:'response-codes', filter:'Client Error (4xx)', columns:['Address','Status Code'],
  });
  assert.deepEqual(catalog.rows.map(row => row['Status Code']), [404]);
  for (const [command, query] of [
    ['views.page', {crawlId, view:'internal', sort:'Address'}],
    ['urls.page', {crawlId, sort:'url'}],
  ]) {
    const complete = await native.call(command, query);
    assert.ok(complete.rows.length > 1);
    const first = await native.call(command, {...query, offset:0, limit:1, includeTotal:true});
    assert.equal(first.total, complete.rows.length);
    assert.deepEqual(first.rows, complete.rows.slice(0, 1));
    const second = await native.call(command, {...query, offset:1, limit:1, includeTotal:false});
    assert.equal(second.total, undefined);
    assert.deepEqual(second.rows, complete.rows.slice(1, 2));
  }
  const extracted = await native.call('views.page', {crawlId, view:'custom-extraction',filter:'Heading ≤ 80'});
  assert.ok(extracted.customMetadata.columns.includes('Heading ≤ 80'));
  assert.ok(!extracted.customMetadata.columns.includes('Heading ≤ 80 copy'));
  assert.ok(extracted.rows.some(row => row['Heading ≤ 80'] === 'Second page'));
  const searched = await native.call('views.page', {crawlId,view:'custom-search',filter:'Stock'});
  assert.deepEqual(searched.rows.map(row => row['Contains: Stock']), [1]);
  const customCsv = join(data,'custom.csv');
  await native.call('views.export_csv',{crawlId,view:'custom-extraction',filter:'Heading ≤ 80',columns:['Address','Heading ≤ 80'],path:customCsv});
  assert.match(await readFile(customCsv,'utf8'), /"Second page"/);
  const h2 = await native.call('views.page', { crawlId, view:'h2' });
  assert.ok(h2.rows.some(row => Object.values(row).includes('Native heading')));
  const missing = await native.call('views.page', { crawlId, view:'page-titles', filter:'Missing' });
  assert.equal(missing.rows.length, 1);
  assert.ok(missing.rows[0].url.endsWith('/missing-title'));
  const canonical = await native.call('views.page', { crawlId, view:'canonicals', filter:'Self Referencing' });
  assert.ok(canonical.rows.some(row => row.url.endsWith('/second')));
  const external = await native.call('views.page', { crawlId, view:'external' });
  assert.equal(external.rows[0].url, 'https://example.org/');
  const redirect = (await native.call('views.page', {crawlId, view:'response-codes', filter:'Redirection (3XX)'})).rows;
  assert.equal(redirect.length, 1);
  const redirectedResponse = await native.call('urls.inspect', {urlId:redirect[0].id, hop:redirect[0].hop});
  assert.equal(redirectedResponse.status, 302);
  assert.ok(redirectedResponse.headers.some(({name, value}) => name === 'set-cookie' && value.startsWith('redirect_session=')));
  assert.equal(redirectedResponse.metadata, undefined);
  const urls = await callTool('spidey_list_urls', { crawlId, search:'Spidey fixture' });
  assert.equal(urls.rows.length, 1);
  const details = await callTool('spidey_inspect_url', { urlId:urls.rows[0].id });
  assert.equal(details.title, 'Spidey fixture');
  assert.ok(details.metadata.some(({label, value}) => label === 'H1' && value === 'Home'));
  assert.equal(details.headers, undefined);
  assert.ok((await callTool('spidey_get_issues', { crawlId })).groups.length > 0);
  const forbidden = await mcp.call('tools/call', { name:'crawl.start', arguments:{seedUrl:seed} });
  assert.equal(forbidden.isError, true);

  const codeInit = await codeMode.call('initialize', { protocolVersion:'2025-11-25', capabilities:{}, clientInfo:{name:'verify',version:'1'} });
  assert.equal(codeInit.protocolVersion, '2025-11-25');
  codeMode.proc.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
  assert.deepEqual((await codeMode.call('tools/list')).tools.map(({ name }) => name), ['search', 'execute']);
  const { url:mcpUrl } = await native.call('mcp.open.v1');
  assert.match(mcpUrl, /^http:\/\/127\.0\.0\.1:\d+\/mcp\/[0-9a-f-]{36}$/);
  assert.equal((await native.call('mcp.open.v1')).url, mcpUrl);
  assert.equal((await fetch(mcpUrl)).status, 405);
  assert.equal((await fetch(new URL('/mcp/invalid', mcpUrl))).status, 404);
  assert.equal((await fetch(mcpUrl, { headers:{ origin:'https://example.org' } })).status, 403);
  const mcpHeaders = { 'content-type':'application/json', accept:'application/json, text/event-stream' };
  let mcpSequence = 0;
  const httpMcp = (message, headers = {}) => fetch(mcpUrl, {
    method:'POST', headers:{ ...mcpHeaders, ...headers }, body:JSON.stringify(message),
    signal:AbortSignal.timeout(7000),
  });
  const callHttp = async (method, params) => {
    const id = ++mcpSequence;
    const response = await httpMcp(mcpEnvelope(id, method, params), { 'mcp-protocol-version':'2025-11-25' });
    assert.equal(response.status, 200);
    const body = await response.json();
    assert.equal(body.id, id);
    assert.equal(body.error, undefined, JSON.stringify(body));
    return body.result;
  };
  const httpInit = await callHttp('initialize', { protocolVersion:'2025-11-25', capabilities:{}, clientInfo:{name:'verify',version:'1'} });
  assert.equal(httpInit.protocolVersion, '2025-11-25');
  const notification = await httpMcp(mcpEnvelope(undefined, 'notifications/initialized'));
  assert.equal(notification.status, 202);
  assert.equal(await notification.text(), '');
  assert.deepEqual((await callHttp('tools/list')).tools.map(({ name }) => name), ['search', 'execute']);
  assert.equal((await httpMcp(mcpEnvelope(1, 'ping'), { 'mcp-protocol-version':'invalid' })).status, 400);
  assert.equal((await httpMcp(mcpEnvelope(1, 'ping', { oversized:'a'.repeat(1024 * 1024) }))).status, 413);
  const codeTool = (name, args) => callHttp('tools/call', { name, arguments:args });
  const discovery = (await codeTool('search', {})).structuredContent;
  assert.equal(discovery.apiVersion, 'spidey.code.v1');
  assert.deepEqual(discovery.methods.map(({ name }) => name), ['spidey.status', 'spidey.urls', 'spidey.issues', 'spidey.inspect']);
  assert.deepEqual((await codeTool('search', { query:'URL metadata' })).structuredContent.methods.map(({ name }) => name), ['spidey.inspect']);
  const execute = code => codeTool('execute', { apiVersion:discovery.apiVersion, code });
  const combined = await execute(`
    const { crawl } = spidey.status();
    const { rows } = spidey.urls({ crawlId:crawl.crawlId, search:'Spidey fixture' });
    const details = spidey.inspect({ urlId:rows[0].id });
    const { groups } = spidey.issues({ crawlId:crawl.crawlId });
    return {
      crawlId:crawl.crawlId, title:details.title, headerless:!('headers' in details),
      issues:groups.map(({ ruleId }) => ruleId),
      globals:[typeof fetch, typeof require, typeof process, typeof std],
    };
  `);
  assert.equal(combined.isError, undefined, JSON.stringify(combined));
  assert.deepEqual(JSON.parse(combined.content[0].text), combined.structuredContent);
  assert.deepEqual(combined.structuredContent.result, {
    crawlId, title:details.title, headerless:true,
    issues:(await callTool('spidey_get_issues', { crawlId })).groups.map(({ ruleId }) => ruleId),
    globals:['undefined', 'undefined', 'undefined', 'undefined'],
  });
  assert.equal((await codeTool('execute', { apiVersion:'spidey.code.v2', code:'return 1;' })).isError, true);
  for (const [code, message] of [
    ['return spidey.start({ seedUrl:"https://example.org" });', /not a function/],
    ['return spidey.status({ sql:"SELECT 1" });', /Unknown argument/],
    ['for (let i = 0; i < 17; i++) spidey.status(); return true;', /at most 16/],
    ['return "a".repeat(150000);', /exceeds 128 KiB/],
    ['globalThis.marker = "previous call"; while (true) {}', /timed out/],
  ]) {
    const failed = await execute(code);
    assert.equal(failed.isError, true, JSON.stringify(failed));
    assert.match(failed.content[0].text, message);
  }
  assert.equal((await execute('return typeof globalThis.marker;')).structuredContent.result, 'undefined');
  assert.equal((await execute(discovery.example)).structuredContent.result.seed, seed);
  console.log('PASS · single Streamable HTTP MCP URL, Code Mode queries, request validation, and stdio compatibility');

  const path = join(data, 'results.csv');
  await native.call('views.export_csv', { crawlId, view:'page-titles', filter:'Missing', columns:['Address','Title 1'], path });
  assert.match(await readFile(path, 'utf8'), /"Address","Title 1"\r\n.*missing-title/);
  const saved = {
    tab:'legacy', search:'missing', sort:'status', descending:true,
    preset:'seo', legacyFilter:'html', hiddenColumns:['contentType'],
    conditions:[{field:'url',operator:'contains',value:'missing'}],
  };
  const {views} = await native.call('views.saved_create', {name:'Missing pages',view:saved});
  assert.deepEqual(views[0].view,saved);
  await assert.rejects(native.call('custom.extractor_create', {name:'Heading ≤ 80',method:'css',expression:'h1'}), /UNIQUE/);
  const backup = join(data,'crawl-workspace.spider.ndjson');
  const exported = await native.call('workspace.export', {path:backup});
  assert.ok(exported.rows > 10);
  await assert.rejects(native.call('workspace.export', {path:join(data,'spider.views.json')}), /database and settings files/);
  const desktopArchive = await readFile(backup,'utf8');

  const web = new DatabaseSync(':memory:');
  try {
    for (const migration of Object.values(migrations)) web.exec(migration);
    const sql = {
      execute: (query, binds = []) => web.prepare(query).run(...binds),
      query: (query, binds = []) => web.prepare(query).all(...binds),
    };
    assert.equal(await restoreWorkspace(sql,new Blob([desktopArchive]),schema.version),exported.rows);
    assert.equal(sql.query('SELECT COUNT(*) AS n FROM custom_extractors')[0].n,2);
    assert.equal(sql.query('SELECT COUNT(*) AS n FROM crawls')[0].n,1);
    sql.execute("UPDATE custom_extractors SET expression='h2' WHERE name='Heading ≤ 80'");
    const webBackup = join(data,'browser.ndjson');
    await writeFile(webBackup,[...workspaceArchive(sql,schema.version)].join(''));
    await native.call('workspace.import',{path:webBackup});
  } finally { web.close(); }

  const afterRestore = (await native.call('custom.extractors')).extractors;
  assert.equal(afterRestore[0].expression,'h2');
  assert.equal(afterRestore[1].expression,'h1');
  assert.equal((await native.call('custom.search_rules')).rules[0].name,'Stock');
  assert.deepEqual((await native.call('views.saved_list')).views,views);
  const corrupt = join(data,'corrupt.ndjson');
  await writeFile(corrupt,desktopArchive.replace(/"crc32":"[a-f0-9]+"/,'"crc32":"invalid"'));
  await assert.rejects(native.call('workspace.import',{path:corrupt}), /checksum/);
  assert.equal((await native.call('custom.extractors')).extractors[0].expression,'h2');
  await writeFile(corrupt,desktopArchive.slice(0,-10));
  await assert.rejects(native.call('workspace.import',{path:corrupt}), /incomplete/);
  assert.equal((await native.call('custom.extractors')).extractors[0].expression,'h2');
  assert.equal((await callTool('spidey_get_status')).crawl.crawlId,crawlId);
  await native.call('runtime.shutdown');
  await native.exit;
  await assert.rejects(() => fetch(mcpUrl, { signal:AbortSignal.timeout(2000) }));
  native = writer();
  await native.call('runtime.initialize');
  assert.equal((await native.call('crawl.latest')).crawl.crawlId, crawlId);
  assert.deepEqual((await native.call('views.saved_list')).views,views);
  assert.deepEqual((await native.call('views.saved_delete',{id:views[0].id})).views,[]);
  for (const [kind, old, patch] of [
    ['extraction', afterRestore[0], {name:'Page title',method:'css',expression:'title',output:'text'}],
    ['search', (await native.call('custom.search_rules')).rules[0], {name:'Updated stock',method:'regex',expression:'Updated',scope:'text',expectation:'does_not_contain'}],
  ]) {
    const key = kind === 'extraction' ? 'extractors' : 'rules';
    const updated = await native.call('custom.rule_update',{kind,id:old.id,...patch});
    assert.equal(updated[key].find(rule => rule.id === old.id).expression,patch.expression);
    const removed = await native.call('custom.rule_delete',{kind,id:old.id});
    assert.ok(!removed[key].some(rule => rule.id === old.id));
  }
  assert.ok((await native.call('views.page',{crawlId,view:'custom-extraction',filter:'Heading ≤ 80'})).rows.some(row => row['Heading ≤ 80'] === 'Second page'));
  assert.deepEqual((await native.call('views.page',{crawlId,view:'custom-search',filter:'Stock'})).rows.map(row => row['Contains: Stock']),[1]);
  const historyBackup = join(data, 'deleted-rules.ndjson');
  await native.call('workspace.export',{path:historyBackup});
  await native.call('workspace.import',{path:historyBackup});
  assert.deepEqual((await native.call('views.page',{crawlId,view:'custom-search',filter:'Stock'})).rows.map(row => row['Contains: Stock']),[1]);
  const keepViews = await native.call('views.saved_create', {name:'Keep saved layout',view:saved});
  const scoped = await native.call('crawl.start', {
    seedUrl: `${seed}scoped`, robotsMode: 'ignore', userAgent: 'SpideyTest/1.0',
    requestHeaders: 'X-Spidey-Test: origin-fixture\nAccept-Language: en', authUser: 'fixture', authPassword: 'local-fixture-secret',
  });
  await assert.rejects(native.call('crawl.delete', {crawlId:scoped.crawlId}), /Stop or pause the crawl/);
  for (let attempt = 0; ; attempt++) {
    const {crawl} = await native.call('crawl.latest');
    if (crawl.state === 'completed') break;
    assert.ok(attempt < 50, 'The authenticated redirect crawl completes');
    await wait(100);
  }
  assert.equal(scopedRequests[0]['user-agent'], 'SpideyTest/1.0');
  assert.equal(scopedRequests[0]['x-spidey-test'], 'origin-fixture');
  assert.equal(scopedRequests[0].authorization, 'Basic ' + Buffer.from('fixture:local-fixture-secret').toString('base64'));
  assert.ok(redirectedRequests.length > 0, 'The cross-origin redirect was fetched');
  for (const headers of redirectedRequests) {
    assert.equal(headers.authorization, undefined);
    assert.equal(headers['x-spidey-test'], undefined);
  }
  const scopedBackup = join(data,'scoped-backup.ndjson');
  await native.call('workspace.export',{path:scopedBackup});
  const archivedSettings = await readFile(scopedBackup,'utf8');
  assert.ok(archivedSettings.includes('SpideyTest/1.0'));
  assert.doesNotMatch(archivedSettings, /local-fixture-secret|origin-fixture/);
  assert.equal((await native.call('crawl.delete',{crawlId})).count,1);
  assert.equal((await native.call('crawl.latest')).crawl.crawlId,scoped.crawlId);
  assert.equal((await native.call('workspace.clear_crawls')).count,1);
  assert.equal((await native.call('crawl.latest')).crawl,null);
  assert.deepEqual(await native.call('views.saved_list'),keepViews);
  assert.ok((await native.call('custom.extractors')).extractors.length > 0);
  console.log('PASS · custom request headers and Basic Auth are origin-scoped and excluded from backups; crawl cleanup preserves workspace settings');

  const tlsKey = join(data, 'dev.key');
  const tlsCert = join(data, 'dev.crt');
  const tlsConfig = fileURLToPath(new URL('./fixtures/localhost-openssl.cnf', import.meta.url));
  execFileSync('openssl', [
    'req', '-config', tlsConfig, '-x509', '-newkey', 'rsa:2048', '-nodes',
    '-keyout', tlsKey, '-out', tlsCert, '-days', '1', '-subj', '/CN=localhost',
  ], { stdio: ['ignore', 'ignore', 'pipe'] });
  const httpsRequests = [];
  httpsFixture = createHttpsServer({ key: await readFile(tlsKey), cert: await readFile(tlsCert) }, (req, res) => {
    httpsRequests.push(req.url);
    switch (req.url) {
      case '/robots.txt':
        return res.writeHead(200, { 'content-type': 'text/plain' }).end('User-agent: *\nDisallow:\n');
      case '/':
        return res.writeHead(200, { 'content-type': 'text/html' }).end(
          `<title>HTTPS home</title><a href="/relative">Relative link</a><a href="https://localhost:${httpsFixture.address().port}/redirect">Absolute link</a>`,
        );
      case '/redirect':
        return res.writeHead(302, { location: '/destination' }).end();
      case '/relative':
        return res.writeHead(200, { 'content-type': 'text/html' }).end('<title>Relative HTTPS page</title><h1>Local heading</h1>');
      case '/destination':
        return res.writeHead(200, { 'content-type': 'text/html' }).end('<title>Redirected HTTPS page</title>');
      default:
        return res.writeHead(404).end();
    }
  }).listen(0, '127.0.0.1');
  await once(httpsFixture, 'listening');
  const localHttps = `https://localhost:${httpsFixture.address().port}/`;
  for (const url of [localHttps, localHttps.replace('localhost', '127.0.0.1')]) {
    assert.equal((await native.call('runtime.fetch_proof', { url })).status, 200);
  }
  const localCrawl = await native.call('crawl.start', { seedUrl: localHttps });
  for (let attempt = 0; ; attempt++) {
    const { crawl } = await native.call('crawl.latest');
    assert.equal(crawl.crawlId, localCrawl.crawlId);
    if (crawl.state === 'completed') break;
    assert.ok(attempt < 50, 'The self-signed localhost crawl completes');
    await wait(100);
  }
  assert.ok(['/robots.txt', '/relative', '/redirect', '/destination'].every(url => httpsRequests.includes(url)));
  const localPages = await native.call('custom.preview_pages', { crawlId: localCrawl.crawlId, search: '/relative' });
  const localPreview = await native.call('custom.preview_page', {
    crawlId: localCrawl.crawlId, urlId: localPages.rows[0].id, rule: pageRule,
  });
  assert.equal(localPreview.value, 'Local heading');
  console.log('PASS · self-signed localhost HTTPS works for connection tests, linked pages, redirects, robots.txt, and live previews');

  const waitForCrawl = async crawlId => {
    for (let attempt = 0; ; attempt++) {
      const { crawl } = await native.call('crawl.latest');
      assert.equal(crawl.crawlId, crawlId);
      if (crawl.state === 'completed') return;
      assert.ok(attempt < 160, JSON.stringify(crawl));
      await wait(100);
    }
  };
  const jsSeed = seed + 'js-seed';
  const raw = await native.call('crawl.start', { seedUrl: jsSeed });
  await waitForCrawl(raw.crawlId);
  const rawRows = (await native.call('urls.page', { crawlId: raw.crawlId })).rows;
  assert.equal(rawRows.find(row => row.url === jsSeed).title, 'Original');
  assert.ok(!rawRows.some(row => row.url.endsWith('/js-child')));
  assert.ok(!javascriptRequests.includes('/js-data'));

  await assert.rejects(native.call('crawl.start', {
    seedUrl: jsSeed, javascriptRendering: true, requestHeaders: 'X-Fixture: secret',
  }), /Choose HTML only/);
  if (process.platform !== 'darwin') {
    await assert.rejects(native.call('crawl.start', {
      seedUrl: jsSeed, javascriptRendering: true,
    }), /JavaScript rendering is available on macOS/);
  } else {
    javascriptRequests.length = 0;
    const rendered = await native.call('crawl.start', { seedUrl: jsSeed, javascriptRendering: true });
    await native.call('crawl.pause', { crawlId: rendered.crawlId });
    native.proc.stdin.end();
    await native.exit;
    native = writer();
    await native.call('runtime.initialize');
    await native.call('crawl.resume', { crawlId: rendered.crawlId });
    await waitForCrawl(rendered.crawlId);
    const renderedRows = (await native.call('urls.page', { crawlId: rendered.crawlId })).rows;
    const renderedSeed = renderedRows.find(row => row.url === jsSeed);
    const renderedDetails = await native.call('urls.inspect', { urlId: renderedSeed.id });
    assert.equal(renderedSeed.title, 'Rendered title');
    assert.equal(renderedSeed.h1, 'Rendered heading');
    assert.equal(renderedSeed.canonical, '/js-child');
    assert.equal(renderedDetails.rendering.originalTitle, 'Original');
    assert.equal(renderedDetails.rendering.originalCanonical, '/js-seed');
    assert.equal(renderedDetails.rendering.status, 'rendered');
    assert.notEqual(renderedDetails.rendering.engineVersion, 'Unknown');
    assert.equal(renderedDetails.rendering.renderedOnlyLinks, 2);
    assert.equal(renderedRows.find(row => row.url.endsWith('/js-raw')).title, 'Raw-only link');
    assert.equal(renderedRows.find(row => row.url.endsWith('/js-grandchild')).title, 'Grandchild');
    assert.ok(javascriptRequests.includes('/js-data'));
    assert.ok(!javascriptRequests.includes('/js-blocked'));
    assert.equal(javascriptRequests.filter(path => path === '/js-seed').length, 1, 'WebKit reuses the original document response');
    const large = await native.call('crawl.start', { seedUrl: seed + 'js-large', javascriptRendering: true });
    await waitForCrawl(large.crawlId);
    const [largeRow] = (await native.call('urls.page', { crawlId: large.crawlId })).rows;
    assert.equal(largeRow.title, 'Large original page');
    assert.match((await native.call('urls.inspect', { urlId: largeRow.id })).rendering.error, /Original HTML exceeds/);
    console.log('PASS · opt-in WebKit crawling survives restart, follows rendered links recursively, retains original evidence and falls back on oversized HTML');
  }
  console.log('PASS · crawl, MCP, filtered CSV, browser ↔ desktop backups, restore rollback, saved views, rule edits, deletions, and historical page previews');
} finally {
  for (const child of children) if (child.exitCode === null) child.stdin.end();
  fixture.close();
  httpsFixture?.closeAllConnections();
  httpsFixture?.close();
  redirectedFixture.closeAllConnections();
  redirectedFixture.close();
  await Promise.allSettled([native.exit, mcp.exit, codeMode.exit]);
  await rm(data, { recursive:true, force:true });
}
