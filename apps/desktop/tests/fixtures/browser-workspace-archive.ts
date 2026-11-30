// Archive format v1 reference codec from Crawl by Lunover.
type Binding = string | number | null;
type Row = Record<string, Binding>;
interface FrontierSql {
  execute(sql: string, bind?: Binding[]): void;
  query(sql: string, bind?: Binding[]): Row[];
}

export const ARCHIVE_VERSION = 1;
type Table = { name: string; columns: string[] };
const excluded = new Set(["schema_migrations", "crawl_page_chunks"]);
const quote = (value: string): string => `"${value.replaceAll('"', '""')}"`;
const crcTable = Uint32Array.from({length:256}, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1;
  return value >>> 0;
});
/** Corruption detection only. A checksum does not authenticate an imported file. */
export class ArchiveChecksum {
  private value = 0xffffffff;
  add(text: string): void {
    for (const byte of new TextEncoder().encode(text)) this.value = (this.value >>> 8) ^ (crcTable[(this.value ^ byte) & 255] ?? 0);
  }
  hex(): string { return ((this.value ^ 0xffffffff) >>> 0).toString(16).padStart(8, "0"); }
}

function tables(sql: FrontierSql): Table[] {
  return sql.query("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
    .filter(row => typeof row.name === "string" && !excluded.has(row.name))
    .map(row => ({ name: String(row.name), columns: sql.query(`PRAGMA table_info(${quote(String(row.name))})`).map(column => String(column.name)) }));
}

export function* boundedTextChunks(lines: Iterable<string>): Generator<string> {
  let buffered = "";
  for (const line of lines) {
    buffered += line;
    while (buffered.length >= 32_000) {
      let end = 32_000;
      if (/[\uD800-\uDBFF]/.test(buffered[end - 1] ?? "")) end--;
      yield buffered.slice(0, end);
      buffered = buffered.slice(end);
    }
  }
  if (buffered) yield buffered;
}

/** Caller holds a read transaction until the stream completes or is cancelled. */
export function* workspaceArchive(sql: FrontierSql, schemaVersion: number): Generator<string> {
  const schema = tables(sql);
  const checksum = new ArchiveChecksum();
  const header = JSON.stringify({ format: "spider-workspace", version: ARCHIVE_VERSION, schemaVersion, tables: schema }) + "\n";
  checksum.add(header);
  yield header;
  let count = 0;
  for (const table of schema) {
    let cursor = 0;
    for (;;) {
      const rows = sql.query(`SELECT rowid AS _archive_cursor, * FROM ${quote(table.name)} WHERE rowid > ? ORDER BY rowid LIMIT 200`, [cursor]);
      if (!rows.length) break;
      for (const row of rows) {
        const line = JSON.stringify({ table: table.name, values: table.columns.map(column => row[column] ?? null) }) + "\n";
        checksum.add(line);
        yield line;
        cursor = Number(row._archive_cursor);
        count++;
      }
    }
  }
  yield JSON.stringify({ end: true, rows: count, crc32: checksum.hex() }) + "\n";
}

async function* archiveLines(file: Blob): AsyncGenerator<string> {
  const reader = file.stream().pipeThrough(new TextDecoderStream("utf-8", { fatal: true })).getReader();
  let buffered = "";
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      buffered += value;
      let end: number;
      while ((end = buffered.indexOf("\n")) >= 0) {
        const line = buffered.slice(0, end);
        buffered = buffered.slice(end + 1);
        if (line.length > 64 * 1024 * 1024) throw new Error("Backup record exceeds import memory budget");
        if (line) yield line;
      }
      if (buffered.length > 64 * 1024 * 1024) throw new Error("Backup record exceeds import memory budget");
    }
    if (buffered.trim()) throw new Error("Backup is incomplete");
  } finally { await reader.cancel(); reader.releaseLock(); }
}

/** Validate against our schema. Import never executes SQL from a backup. */
export async function restoreWorkspace(sql: FrontierSql, file: Blob, schemaVersion: number): Promise<number> {
  if (!(file instanceof Blob)) throw new Error("Choose a Crawl workspace backup");
  const schema = tables(sql);
  let started = false;
  let ended = false;
  let count = 0;
  const checksum = new ArchiveChecksum();
  try {
    for await (const line of archiveLines(file)) {
      const row = JSON.parse(line) as { format?: string; version?: number; schemaVersion?: number; tables?: Table[]; table?: string; values?: Binding[]; end?: boolean; rows?: number; crc32?: string };
      if (!started) {
        if (row.format !== "spider-workspace" || row.version !== ARCHIVE_VERSION || (!Number.isSafeInteger(row.schemaVersion) || (row.schemaVersion ?? 0) < 12 || (row.schemaVersion ?? 0) > schemaVersion) || JSON.stringify(row.tables) !== JSON.stringify(schema)) throw new Error("Backup format or schema version is incompatible");
        sql.execute("BEGIN IMMEDIATE");
        started = true;
        checksum.add(line + "\n");
        sql.execute("PRAGMA defer_foreign_keys = ON");
        for (const table of [...schema].reverse()) sql.execute(`DELETE FROM ${quote(table.name)}`);
        sql.execute("DELETE FROM crawl_page_chunks");
        continue;
      }
      if (ended) throw new Error("Backup has data after its completion marker");
      if (row.end === true) {
        if (row.rows !== count || row.crc32 !== checksum.hex()) throw new Error("Backup row count or checksum does not match");
        ended = true;
        continue;
      }
      const table = schema.find(table => table.name === row.table);
      checksum.add(line + "\n");
      if (!table || !Array.isArray(row.values) || row.values.length !== table.columns.length || row.values.some(value => value !== null && typeof value !== "string" && (typeof value !== "number" || !Number.isFinite(value)))) throw new Error("Invalid backup record");
      sql.execute(`INSERT INTO ${quote(table.name)}(${table.columns.map(quote).join(",")}) VALUES(${table.columns.map(() => "?").join(",")})`, row.values);
      count++;
    }
    if (!started || !ended) throw new Error("Backup is incomplete");
    if (sql.query("SELECT 1 FROM url_claims LIMIT 1").length || sql.query("SELECT 1 FROM crawls WHERE state IN ('running','stopping') LIMIT 1").length) throw new Error("Backup contains unfinished active work");
    if (sql.query("SELECT 1 FROM page_metadata WHERE indexability NOT IN ('indexable','non_indexable','unknown') LIMIT 1").length || sql.query("SELECT 1 FROM fetches WHERE body_state NOT IN ('complete','skipped','truncated') OR size_state NOT IN ('measured','declared','partial','unknown') LIMIT 1").length) throw new Error("Backup contains invalid display states");
    for (const [table, column] of [["crawl_settings", "settings_json"], ["crawl_events", "payload_json"], ["issue_occurrences", "evidence_json"]] as const) {
      if (sql.query(`SELECT 1 FROM ${quote(table)} WHERE NOT json_valid(${quote(column)}) LIMIT 1`).length) throw new Error("Backup contains invalid structured evidence");
    }
    if (sql.query("PRAGMA foreign_key_check").length || sql.query("PRAGMA quick_check")[0]?.quick_check !== "ok" || sql.query("SELECT id FROM projects WHERE id='default'").length !== 1) throw new Error("Backup database integrity check failed");
    sql.execute("COMMIT");
    return count;
  } catch (error) {
    if (started) sql.execute("ROLLBACK");
    throw error;
  }
}
