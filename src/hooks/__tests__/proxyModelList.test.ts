import { buildProxyModels, IMAGE_MODEL_ID, isCompliantModel } from '../proxyModelList';

function assertOk(cond: boolean, msg?: string): asserts cond {
    if (!cond) throw new Error(msg || 'assertion failed');
}
const assert = {
    ok: (cond: unknown, msg?: string) => assertOk(Boolean(cond), msg),
    equal: (a: unknown, b: unknown) => {
        if (a !== b) throw new Error(`expected ${String(b)}, got ${String(a)}`);
    },
};

let passed = 0;
function test(name: string, fn: () => void) {
    try {
        fn();
        passed++;
        console.log(`  ok  ${name}`);
    } catch (err) {
        console.error(`  FAIL ${name}`);
        throw err;
    }
}

test('maps agy catalog to canonical ids, groups and derived bare models', () => {
    const list = buildProxyModels({
        agyModels: [
            'Gemini-4-Neon-High',
            'claude-sonnet-4-6',
            'gpt-oss-120b-medium',
            'chat_internal_thing',
            'tab_autocomplete',
        ],
    });
    const ids = list.map(m => m.id);
    assert.ok(ids.includes('gemini-4-neon-high'));
    assert.ok(ids.includes('gemini-4-neon'), 'bare model derived from -high variant');
    assert.ok(ids.includes('gemini-3.1-flash-image'), 'gateway image model always present with agy models');
    assert.ok(ids.includes('claude-sonnet-4-6'));
    assert.ok(ids.includes('gpt-oss-120b'), 'bare model derived from -medium variant');
    assert.ok(!ids.includes('chat_internal_thing'));

    const neon = list.find(m => m.id === 'gemini-4-neon-high')!;
    assert.equal(neon.group, 'Gemini 4');
    assert.equal(neon.name, neon.id);
    assert.equal(neon.desc, neon.id);
    const claude = list.find(m => m.id === 'claude-sonnet-4-6')!;
    assert.equal(claude.group, 'Claude');
    assert.ok(ids.indexOf('gemini-4-neon') < ids.indexOf('claude-sonnet-4-6'), 'Gemini group sorts before Claude');
});

test('does not invent catalog models when agy returns non-empty models', () => {
    const list = buildProxyModels({ agyModels: ['gemini-4-carbon'] });
    const ids = list.map(m => m.id);
    assert.ok(!ids.includes('claude-opus-5-5'), 'unlisted model must not be injected');
    assert.ok(ids.includes(IMAGE_MODEL_ID));
});

test('falls back to provided catalog only when agy catalog is empty', () => {
    const list = buildProxyModels({
        agyModels: [],
        fallbackModelIds: ['gemini-4-neon-high', 'claude-sonnet-4-6', 'gemini-3.1-flash-image'],
    });
    const ids = list.map(m => m.id);
    assert.ok(ids.includes('gemini-4-neon-high'));
    assert.ok(ids.includes('gemini-4-neon'));
    assert.ok(ids.includes('claude-sonnet-4-6'));
});

test('includes explicit custom mapping aliases and non-auto targets', () => {
    const list = buildProxyModels({
        agyModels: ['gemini-4-neon'],
        customMapping: {
            'my-alias-model': 'gemini-4-carbon-high',
            'auto-alias': 'auto:smart',
            'gemini-*': 'gemini-4-argon',
        },
    });
    const ids = list.map(m => m.id);
    assert.ok(ids.includes('my-alias-model'));
    assert.ok(ids.includes('gemini-4-carbon-high'));
    assert.ok(ids.includes('auto-alias'), 'alias key itself is a valid model id');
    assert.ok(!ids.some(id => id.startsWith('auto:')), 'auto: target is not a model id');
    assert.ok(!ids.includes('gemini-*'));
});

test('filters retired or internal entries via isCompliantModel', () => {
    assert.equal(isCompliantModel('gemini-2.5-pro'), false);
    assert.equal(isCompliantModel('claude-3-5-sonnet'), false);
    assert.equal(isCompliantModel('claude-sonnet-4-6'), true);
    assert.equal(isCompliantModel(IMAGE_MODEL_ID), true);
});

console.log(`\n${passed} passed`);
