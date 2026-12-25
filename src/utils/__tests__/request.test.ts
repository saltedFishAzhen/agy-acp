type CapturedFetch = {
  url: string;
  method: string;
  body?: string;
};

function assertEqual(actual: unknown, expected: unknown, label?: string) {
  if (actual !== expected) {
    throw new Error(
      `${label ? `${label}: ` : ''}expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`,
    );
  }
}

function assertDeepEqual(actual: unknown, expected: unknown, label?: string) {
  const actualJson = JSON.stringify(actual);
  const expectedJson = JSON.stringify(expected);
  if (actualJson !== expectedJson) {
    throw new Error(
      `${label ? `${label}: ` : ''}expected ${expectedJson}, got ${actualJson}`,
    );
  }
}

async function runTests() {
  const captured: CapturedFetch[] = [];
  let mockJsonResponse: unknown = {};

  const memoryStorage = {
    getItem: () => null,
    setItem: () => {},
    removeItem: () => {},
  };

  (globalThis as Record<string, unknown>).window = {
    location: { origin: 'http://127.0.0.1:8045', protocol: 'http:' },
    dispatchEvent: () => true,
  };
  (globalThis as Record<string, unknown>).sessionStorage = memoryStorage;
  (globalThis as Record<string, unknown>).localStorage = memoryStorage;
  (globalThis as Record<string, unknown>).fetch = async (
    url: string | URL | Request,
    init?: RequestInit,
  ) => {
    captured.push({
      url: String(url),
      method: init?.method || 'GET',
      body: typeof init?.body === 'string' ? init.body : undefined,
    });
    return {
      ok: true,
      status: 200,
      text: async () => JSON.stringify(mockJsonResponse),
      json: async () => mockJsonResponse,
    } as Response;
  };

  const { request } = await import('../request');

  let passed = 0;
  let failed = 0;

  async function test(name: string, fn: () => Promise<void>) {
    captured.length = 0;
    try {
      await fn();
      console.log(`  ok  ${name}`);
      passed++;
    } catch (error) {
      console.error(`  FAIL ${name}:`, error);
      failed++;
    }
  }

  await test('sends the exact confirmed debug directory in the DELETE body', async () => {
    const expectedDir = '/tmp/日志 + #1/saved ';
    await request('clear_debug_files', { expectedDir });
    assertDeepEqual(captured.pop(), {
      url: '/api/debug/files',
      method: 'DELETE',
      body: JSON.stringify({ expectedDir }),
    }, 'cleanup confirmation must travel in the JSON body');
  });

  await test('keeps path and query parameters for other DELETE commands', async () => {
    await request('delete_user_token', { id: 'tok/a', flag: 'test' });
    assertDeepEqual(captured.pop(), {
      url: '/api/user-tokens/tok%2Fa?flag=test',
      method: 'DELETE',
      body: undefined,
    }, 'other DELETE commands keep path and query parameters');
  });

  await test('rejects unmapped commands in Web mode', async () => {
    let rejected = false;
    try {
      await request('unmapped_command_for_test');
    } catch {
      rejected = true;
    }
    assertEqual(rejected, true, 'unmapped command must not succeed');
    assertEqual(captured.length, 0, 'unmapped command makes no HTTP requests');
  });

  await test('preserves query params matching URL substrings and substitutes path keys', async () => {
    mockJsonResponse = [];
    await request('get_proxy_logs_paginated', {
      limit: 100,
      offset: 0,
      filter: 'api',
      errors_only: false,
    });
    assertEqual(captured.length, 1, 'request count');
    assertEqual(captured[0].method, 'GET', 'method');
    assertEqual(
      captured[0].url,
      '/api/logs?limit=100&offset=0&filter=api&errors_only=false',
      'url',
    );
  });

  await test('maps minute stats and Droid sync endpoints accurately', async () => {
    mockJsonResponse = { ok: true };
    await request('get_token_stats_minute', { minutes: 60, stepMinutes: 5 });
    await request('get_token_stats_model_trend_minute', { minutes: 60 });

    mockJsonResponse = 2;
    const count = await request<number>('execute_droid_sync', { force: true });
    assertEqual(count, 2, 'droid sync count');

    assertDeepEqual(
      captured.map((c) => `${c.method} ${c.url}`),
      [
        'GET /api/stats/token/minute?minutes=60&stepMinutes=5',
        'GET /api/stats/token/model-trend/minute?minutes=60',
        'POST /api/proxy/droid/sync',
      ],
      'mapped requests',
    );
    assertEqual(captured[2].body, JSON.stringify({ force: true }), 'droid sync body');
  });

  await test('sends local usage millisecond bounds without serializing open endpoints', async () => {
    mockJsonResponse = { sources: [] };
    const report = await request('get_local_recorded_usage', {
      startTsMs: 1796428800000,
      endTsMs: null,
    });
    assertEqual(captured.length, 1, 'local usage request count');
    assertEqual(captured[0].method, 'GET', 'local usage method');
    assertEqual(captured[0].url, '/api/stats/token/local?startTsMs=1796428800000', 'local usage URL');
    assertEqual(captured[0].body, undefined, 'local usage has no body');
    assertDeepEqual(report, { sources: [] }, 'report');
  });

  await test('substitutes id into user token PATCH path without duplicating in body', async () => {
    mockJsonResponse = { ok: true };
    await request('update_user_token', {
      id: 'tok-123',
      username: 'alice',
    });
    assertEqual(captured.length, 1, 'request count');
    assertEqual(captured[0].method, 'PATCH', 'method');
    assertEqual(captured[0].url, '/api/user-tokens/tok-123', 'url');
    assertEqual(captured[0].body, JSON.stringify({ username: 'alice' }), 'body');
  });

  await test('maps get_acp_status to the Web ACP status endpoint via GET', async () => {
    mockJsonResponse = {
      running: true,
      logged_in: true,
      agy_version: '1.6.4',
      models: ['gemini-4-neon-high'],
      error: null,
    };
    const status = await request('get_acp_status');
    assertDeepEqual(captured.pop(), {
      url: '/api/proxy/acp/status',
      method: 'GET',
      body: undefined,
    });
    assertEqual((status as { running: boolean }).running, true, 'status payload');
  });

  console.log(`\n${passed} passed, ${failed} failed`);
  if (failed > 0) {
    throw new Error(`${failed} test(s) failed`);
  }
}

runTests();
