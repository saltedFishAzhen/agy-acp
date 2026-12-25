/**
 * Unit tests for formatBytes and formatCompactNumber.
 * Run: npx tsx src/utils/__tests__/format.test.ts
 */
import { formatBytes, formatCompactNumber } from '../format';

let passed = 0;
let failed = 0;

function assertEqual<T>(actual: T, expected: T, label?: string): void {
    if (actual !== expected) {
        throw new Error(`${label ? `${label}: ` : ''}expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    }
}

function test(name: string, fn: () => void): void {
    try {
        fn();
        passed++;
        console.log(`  ok  ${name}`);
    } catch (err) {
        failed++;
        console.error(`  FAIL  ${name}:`, err);
    }
}

test('formatCompactNumber formats zero, small integers and large magnitudes', () => {
    assertEqual(formatCompactNumber(0), '0');
    assertEqual(formatCompactNumber(999), '999');
    assertEqual(formatCompactNumber(1500), '1.5k');
    assertEqual(formatCompactNumber(12000), '12k');
    assertEqual(formatCompactNumber(2500000), '2.5M');
    assertEqual(formatCompactNumber(-1500), '-1.5k');
});

test('formatBytes formats zero and binary magnitudes', () => {
    assertEqual(formatBytes(0), '0 Bytes');
    assertEqual(formatBytes(1024), '1 KB');
    assertEqual(formatBytes(1536), '1.5 KB');
    assertEqual(formatBytes(1048576), '1 MB');
});

console.log(`\nFormat tests: ${passed} passed, ${failed} failed`);
if (failed > 0) {
    throw new Error(`${failed} format test(s) failed`);
}
