/**
 * Standalone assertion script for dashboard overview pure helpers.
 * Run: npx tsx src/components/dashboard/overviewUtils.test.ts
 */
import {
    filterModels,
    maxModelTokens,
    normalizeLogTimestampMs,
    resolveLogModel,
    resolveProxySuccessRate,
    resolveUsageRange,
    selectTopModels,
    type ModelTokenStat,
} from './overviewUtils';

let passed = 0;
function assert(cond: boolean, msg: string): void {
    if (!cond) throw new Error(`Assertion failed: ${msg}`);
    passed++;
}

function assertEqual<T>(actual: T, expected: T, label?: string): void {
    const a = JSON.stringify(actual);
    const b = JSON.stringify(expected);
    assert(a === b, `${label || 'value'}: expected ${b}, got ${a}`);
}

// resolveUsageRange: local midnight and rolling windows, seconds unit
const noon = new Date(2026, 11, 25, 12, 30, 0, 0);
const midnight = new Date(2026, 11, 25, 0, 0, 0, 0);
assertEqual(resolveUsageRange('today', noon), {
    hours: 24,
    startTs: Math.floor(midnight.getTime() / 1000),
}, 'today range');
assertEqual(resolveUsageRange('24h', noon), {
    hours: 24,
    startTs: Math.floor(noon.getTime() / 1000) - 86400,
}, '24h range');
const sixDaysAgoMidnight = new Date(2026, 11, 19, 0, 0, 0, 0);
assertEqual(resolveUsageRange('7d', noon), {
    hours: 168,
    startTs: Math.floor(sixDaysAgoMidnight.getTime() / 1000),
}, '7d range');
assertEqual(resolveUsageRange('today', new Date(0)).startTs, 0, 'non-negative startTs');

// filterModels: dedupe, trim, case-insensitive search, safe on bad input
assertEqual(filterModels(null, ''), []);
assertEqual(filterModels(['gemini-3-pro', ' gemini-3-pro ', '', 'claude-sonnet'], ''), [
    'gemini-3-pro',
    'claude-sonnet',
]);
assertEqual(filterModels(['gemini-3-pro', 'Gemini-3-Flash', 'claude-sonnet'], 'GEMINI'), [
    'gemini-3-pro',
    'Gemini-3-Flash',
]);
assertEqual(filterModels(['a', 'b'], 'zzz'), []);

// selectTopModels: sort desc by total_tokens, tie-break request_count, limit, filter zero-activity
const modelRows: ModelTokenStat[] = [
    { model: 'b', total_tokens: 100, request_count: 2 },
    { model: 'a', total_tokens: 100, request_count: 5 },
    { model: 'c', total_tokens: 500, request_count: 1 },
    { model: 'zero', total_tokens: 0, request_count: 0 },
    { model: 'd', total_tokens: Number.NaN, request_count: 3 },
];
assertEqual(selectTopModels(modelRows, 2).map(m => m.model), ['c', 'a']);
assertEqual(selectTopModels(modelRows, 10).map(m => m.model), ['c', 'a', 'b', 'd']);
assertEqual(maxModelTokens(selectTopModels(modelRows, 5)), 500);
assertEqual(maxModelTokens([]), 0);

// resolveProxySuccessRate
assertEqual(resolveProxySuccessRate(null), null);
assertEqual(resolveProxySuccessRate({ total_requests: 0, success_count: 0, error_count: 0 }), null);
assertEqual(resolveProxySuccessRate({ total_requests: 3, success_count: 1, error_count: 2 }), 33.3);

// normalizeLogTimestampMs & resolveLogModel
assertEqual(normalizeLogTimestampMs(1700000000000), 1700000000000);
assertEqual(normalizeLogTimestampMs(1700000000), 1700000000000);
assertEqual(normalizeLogTimestampMs(0), 0);
assertEqual(resolveLogModel({ model: 'req-model', mapped_model: 'real-model' }), 'req-model');
assertEqual(resolveLogModel({ model: ' ', mapped_model: 'real-model' }), 'real-model');
assertEqual(resolveLogModel({}), '');

console.log(`overviewUtils.test.ts: ${passed} assertions passed`);
