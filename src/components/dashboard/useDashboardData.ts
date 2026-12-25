import { useCallback, useEffect, useRef, useState } from 'react';
import { request } from '../../utils/request';
import { useAcpStore } from '../../stores/useAcpStore';
import { useConfigStore } from '../../stores/useConfigStore';
import {
    resolveUsageRange,
    type ModelTokenStat,
    type ProxyStatsData,
    type TokenSummaryData,
    type UsageRangeKey,
} from './overviewUtils';

export interface ProxyStatusInfo {
    running: boolean;
    port: number;
    base_url: string;
}

export function toErrorMessage(err: unknown): string {
    if (err instanceof Error) return err.message;
    if (typeof err === 'string' && err.trim()) return err;
    try {
        return JSON.stringify(err);
    } catch {
        return String(err);
    }
}

export function useDashboardData() {
    const acpStatus = useAcpStore(s => s.status);
    const acpLoading = useAcpStore(s => s.loading);
    const acpLoadError = useAcpStore(s => s.loadError);
    const fetchAcpStatus = useAcpStore(s => s.fetchStatus);

    const [proxyStatus, setProxyStatus] = useState<ProxyStatusInfo | null>(null);
    const [proxyStatusLoading, setProxyStatusLoading] = useState(true);
    const [proxyStatusError, setProxyStatusError] = useState<string | null>(null);

    const [proxyStats, setProxyStats] = useState<ProxyStatsData | null>(null);
    const [proxyStatsError, setProxyStatsError] = useState<string | null>(null);

    const [usageRange, setUsageRangeState] = useState<UsageRangeKey>('today');
    const [summary, setSummary] = useState<TokenSummaryData | null>(null);
    const [summaryLoading, setSummaryLoading] = useState(true);
    const [summaryError, setSummaryError] = useState<string | null>(null);

    const [modelsStats, setModelsStats] = useState<ModelTokenStat[] | null>(null);
    const [modelsLoading, setModelsLoading] = useState(true);
    const [modelsError, setModelsError] = useState<string | null>(null);

    const [refreshing, setRefreshing] = useState(false);
    const [proxyActionLoading, setProxyActionLoading] = useState(false);

    const mountedRef = useRef(true);
    const usageSeqRef = useRef(0);

    const loadProxyStatus = useCallback(async () => {
        setProxyStatusLoading(true);
        try {
            const res = await request<ProxyStatusInfo>('get_proxy_status');
            if (!mountedRef.current) return;
            setProxyStatus({
                running: !!res?.running,
                port: Number(res?.port ?? 0),
                base_url: typeof res?.base_url === 'string' ? res.base_url : '',
            });
            setProxyStatusError(null);
        } catch (err) {
            if (!mountedRef.current) return;
            setProxyStatusError(toErrorMessage(err));
        } finally {
            if (mountedRef.current) setProxyStatusLoading(false);
        }
    }, []);

    const loadProxyStats = useCallback(async () => {
        try {
            const res = await request<ProxyStatsData>('get_proxy_stats');
            if (!mountedRef.current) return;
            setProxyStats({
                total_requests: Number(res?.total_requests ?? 0),
                success_count: Number(res?.success_count ?? 0),
                error_count: Number(res?.error_count ?? 0),
            });
            setProxyStatsError(null);
        } catch (err) {
            if (!mountedRef.current) return;
            setProxyStatsError(toErrorMessage(err));
        }
    }, []);

    const loadUsage = useCallback(async (range: UsageRangeKey) => {
        const seq = ++usageSeqRef.current;
        const params = resolveUsageRange(range);
        setSummaryLoading(true);
        setModelsLoading(true);

        const summaryTask = request<TokenSummaryData>('get_token_stats_summary', params)
            .then(res => {
                if (!mountedRef.current || seq !== usageSeqRef.current) return;
                setSummary({
                    total_input_tokens: Number(res?.total_input_tokens ?? 0),
                    total_output_tokens: Number(res?.total_output_tokens ?? 0),
                    total_cached_tokens: Number(res?.total_cached_tokens ?? 0),
                    total_reasoning_tokens: Number(res?.total_reasoning_tokens ?? 0),
                    total_tokens: Number(res?.total_tokens ?? 0),
                    total_requests: Number(res?.total_requests ?? 0),
                    avg_ttft_ms: res?.avg_ttft_ms ?? null,
                });
                setSummaryError(null);
            })
            .catch(err => {
                if (!mountedRef.current || seq !== usageSeqRef.current) return;
                setSummaryError(toErrorMessage(err));
            })
            .finally(() => {
                if (mountedRef.current && seq === usageSeqRef.current) setSummaryLoading(false);
            });

        const modelsTask = request<ModelTokenStat[]>('get_token_stats_by_model', {
            ...params,
            viewMode: 'routed',
        })
            .then(res => {
                if (!mountedRef.current || seq !== usageSeqRef.current) return;
                setModelsStats(Array.isArray(res) ? res : []);
                setModelsError(null);
            })
            .catch(err => {
                if (!mountedRef.current || seq !== usageSeqRef.current) return;
                setModelsError(toErrorMessage(err));
            })
            .finally(() => {
                if (mountedRef.current && seq === usageSeqRef.current) setModelsLoading(false);
            });

        await Promise.all([summaryTask, modelsTask]);
    }, []);

    useEffect(() => {
        mountedRef.current = true;
        void fetchAcpStatus();
        void loadProxyStatus();
        void loadProxyStats();
        void loadUsage(usageRange);
        return () => {
            mountedRef.current = false;
            usageSeqRef.current += 1;
        };
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [fetchAcpStatus, loadProxyStatus, loadProxyStats, loadUsage]);

    const refreshAll = useCallback(async () => {
        if (refreshing) return;
        setRefreshing(true);
        try {
            await Promise.all([
                fetchAcpStatus(),
                loadProxyStatus(),
                loadProxyStats(),
                loadUsage(usageRange),
            ]);
        } finally {
            if (mountedRef.current) setRefreshing(false);
        }
    }, [fetchAcpStatus, loadProxyStatus, loadProxyStats, loadUsage, usageRange, refreshing]);

    const setUsageRange = useCallback((next: UsageRangeKey) => {
        setUsageRangeState(next);
        void loadUsage(next);
    }, [loadUsage]);

    const toggleProxy = useCallback(async (): Promise<{ ok: boolean; error?: string }> => {
        if (proxyActionLoading) return { ok: false };
        setProxyActionLoading(true);
        try {
            if (proxyStatus?.running) {
                await useConfigStore.getState().mutateConfig(() => request('stop_proxy_service'));
            } else {
                await useConfigStore.getState().mutateConfig(current =>
                    request('start_proxy_service', { config: current.proxy })
                );
            }
            await Promise.all([loadProxyStatus(), loadProxyStats()]);
            return { ok: true };
        } catch (err) {
            await loadProxyStatus();
            return { ok: false, error: toErrorMessage(err) };
        } finally {
            if (mountedRef.current) setProxyActionLoading(false);
        }
    }, [loadProxyStatus, loadProxyStats, proxyActionLoading, proxyStatus?.running]);

    return {
        acpStatus,
        acpLoading,
        acpLoadError,
        proxyStatus,
        proxyStatusLoading,
        proxyStatusError,
        proxyStats,
        proxyStatsError,
        usageRange,
        summary,
        summaryLoading,
        summaryError,
        modelsStats,
        modelsLoading,
        modelsError,
        refreshing,
        proxyActionLoading,
        refreshAll,
        setUsageRange,
        toggleProxy,
    };
}
