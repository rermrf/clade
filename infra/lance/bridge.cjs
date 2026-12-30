// Narrow stdio binding to the native LanceDB SDK. No SQL, file paths, or
// executable expressions come from CLI input. Only ordinal ranks leave Lance.
const lance = require('@lancedb/lancedb');
const fs = require('fs');
const valid = name => /^m2_[a-f0-9]{32}$/.test(name);
async function run({ table, rows, prune, text, vector }) {
    if (!valid(table)) throw Error('table');
    const db = await lance.connect('/index');
    if (rows) {
        const collected = [];
        for (const old of prune) {
            if (!valid(old) || old === table) throw Error('prune');
            try {
                await db.dropTable(old);
            } catch {
                // An earlier sweep may have finished before its SQL commit.
                if (fs.existsSync(`/index/${old}.lance`)) continue;
            }
            collected.push(old);
        }
        const t = await db.createTable(table, rows);
        await t.createIndex('terms', {config: lance.Index.fts({
            baseTokenizer: 'whitespace', stem: false, removeStopWords: false, maxTokenLength: 96
        })});
        return {count: await t.countRows(), collected};
    }
    const t = await db.openTable(table);
    async function ranks(factory, column) {
        if (!factory) return [];
        const found = await factory().select(['ordinal', column]).limit(80).toArray();
        return found.map(r => ({ordinal: Number(r.ordinal), score: r[column]}));
    }
    const [lexical, dense] = await Promise.allSettled([
        ranks(text && (() => t.query().fullTextSearch(text)), '_score'),
        ranks(vector && (() => t.vectorSearch(vector).bypassVectorIndex().distanceType('cosine')), '_distance'),
    ]);
    if (!((text && lexical.value) || (vector && dense.value))) throw Error('index');
    const failed = !lexical.value ? 'text' : !dense.value ? 'vector' : '';
    return {lexical: lexical.value ?? [], dense: dense.value ?? [], failed};
}
run(JSON.parse(fs.readFileSync(0, 'utf8')))
    .then(result => process.stdout.write(JSON.stringify(result)))
    .catch(() => { process.exitCode = 1; });
