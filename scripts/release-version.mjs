import { readFileSync } from 'node:fs';

const { version, spideyBuild } = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
const [tag, ...extra] = process.argv.slice(2);
const versionPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-beta\.[1-9]\d*)?$/;

if (!versionPattern.test(version) || !Number.isInteger(spideyBuild) || spideyBuild < 1 || spideyBuild > 9999) {
  throw new Error('Set a release version and a positive spideyBuild number in package.json.');
}
if (extra.length || (tag !== undefined && ![`v${version}`, `preview-${version}`].includes(tag))) {
  throw new Error(`The release tag must match v${version} or preview-${version}.`);
}
process.stdout.write(`${version} ${spideyBuild}\n`);
