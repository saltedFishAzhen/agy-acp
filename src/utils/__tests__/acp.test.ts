import { resolveAcpBadgeKind } from '../acp';
import type { AcpStatus } from '../../types/config';

function assertEqual(actual: unknown, expected: unknown, label: string): void {
    if (actual !== expected) {
        throw new Error(`${label}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    }
}

let passed = 0;
let failed = 0;

function test(name: string, fn: () => void): void {
    try {
        fn();
        passed += 1;
        console.log(`  ok  ${name}`);
    } catch (err) {
        failed += 1;
        console.error(`  FAIL ${name}:`, err);
    }
}

const baseStatus: AcpStatus = {
    enabled: true,
    running: true,
    logged_in: true,
    agy_version: '1.6.4',
    models: ['gemini-4-neon-high'],
    error: null,
};

test('prefers error badge on request failure even when toggle is off', () => {
    assertEqual(resolveAcpBadgeKind(false, null, 'HTTP Error 404'), 'error', 'load error badge');
});

test('prefers error badge when backend status carries error message', () => {
    const status: AcpStatus = { ...baseStatus, error: 'agy spawn failed' };
    assertEqual(resolveAcpBadgeKind(true, status, null), 'error', 'status error badge');
});

test('shows disabled badge when toggle off and status disabled', () => {
    assertEqual(resolveAcpBadgeKind(false, { ...baseStatus, enabled: false }, null), 'disabled', 'disabled badge');
});

test('shows not_logged_in badge when enabled but not logged in', () => {
    const status: AcpStatus = { ...baseStatus, running: false, logged_in: false };
    assertEqual(resolveAcpBadgeKind(true, status, null), 'not_logged_in', 'not logged in badge');
});

test('shows running badge when enabled, logged in and running', () => {
    assertEqual(resolveAcpBadgeKind(true, baseStatus, null), 'running', 'running badge');
});

test('shows error badge when enabled but backend reports neither running nor error', () => {
    const status: AcpStatus = { ...baseStatus, running: false };
    assertEqual(resolveAcpBadgeKind(true, status, null), 'error', 'not running badge');
});

test('shows not_logged_in badge when backend offers a login command alongside the error', () => {
    const status: AcpStatus = {
        ...baseStatus,
        logged_in: false,
        login_command: 'agy acp --login --gemini-dir "/data/gemini"',
        error: 'agy is not logged in',
    };
    assertEqual(resolveAcpBadgeKind(true, status, null), 'not_logged_in', 'login command badge');
});

console.log(`\n${passed} passed, ${failed} failed`);
if (failed > 0) {
    throw new Error(`${failed} test(s) failed`);
}
