const create = require('@anylang/bergamot-wasm');
const fs = require('node:fs');
const path = require('node:path');

// Pinned Firefox translation models ship in parts. Load only the requested direction, without network access.
async function translate(texts, from, to) {
    const mt = await create({ wasmBinary: fs.readFileSync(require.resolve('@anylang/bergamot-wasm/wasm')) });
    const manifest = require.resolve('@langle/mt-' + from + '-' + to + '/manifest.json');
    const { files, gemmPrecision } = require(manifest);
    function load(key, alignment) {
        const { parts, size } = files[key];
        const memory = new mt.AlignedMemory(size, alignment);
        const data = Buffer.concat(parts.map(p => fs.readFileSync(path.join(path.dirname(manifest), p.path))));
        memory.getByteArrayView().set(data);
        return memory;
    }
    const vocab = new mt.AlignedMemoryList();
    vocab.push_back(load('vocab', 64));
    const config = `beam-size: 1
gemm-precision: ${gemmPrecision}
skip-cost: true
alignment: soft
quiet: true
quiet-translation: true
max-length-break: 128
mini-batch-words: 1024
workspace: 128
max-length-factor: 2.0
`;
    const model = new mt.TranslationModel(config, load('model', 256), load('lex', 64), vocab, null);
    const service = new mt.BlockingService({ cacheSize: 0 });
    const input = new mt.VectorString();
    const options = new mt.VectorResponseOptions();
    for (const text of texts) {
        input.push_back(text);
        options.push_back({ alignment: false, html: false, qualityScores: false });
    }
    const result = service.translate(model, input, options);
    try {
        return texts.map((_, i) => result.get(i).getTranslatedText());
    } finally {
        for (const item of [result, options, input, service, model, vocab]) item.delete();
    }
}
module.exports = translate;
