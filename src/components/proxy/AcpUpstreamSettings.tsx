import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Check, Copy, RefreshCw } from 'lucide-react';
import { request as invoke } from '../../utils/request';
import { copyToClipboard } from '../../utils/clipboard';
import { cn } from '../../utils/cn';
import { resolveAcpBadgeKind, type AcpBadgeKind } from '../../utils/acp';
import type { AcpConfig, AcpStatus } from '../../types/config';

interface AcpUpstreamSettingsProps {
    config?: AcpConfig;
    onChange: (updates: Partial<AcpConfig>) => void;
}

const BADGE_CLASS: Record<AcpBadgeKind, string> = {
    disabled: 'bg-gray-100 text-gray-600 border-gray-200 dark:bg-base-200 dark:text-gray-400 dark:border-base-300',
    running: 'bg-emerald-50 text-emerald-700 border-emerald-200 dark:bg-emerald-950/50 dark:text-emerald-400 dark:border-emerald-800/60',
    not_logged_in: 'bg-amber-50 text-amber-700 border-amber-200 dark:bg-amber-950/50 dark:text-amber-400 dark:border-amber-800/60',
    error: 'bg-rose-50 text-rose-700 border-rose-200 dark:bg-rose-950/50 dark:text-rose-400 dark:border-rose-800/60',
};

export function AcpUpstreamSettings({ config, onChange }: AcpUpstreamSettingsProps) {
    const { t } = useTranslation();
    const enabled = config?.enabled ?? false;
    const geminiDir = config?.gemini_dir ?? '';
    const agyPath = config?.agy_path ?? '';

    const [status, setStatus] = useState<AcpStatus | null>(null);
    const [loadError, setLoadError] = useState<string | null>(null);
    const [loading, setLoading] = useState(false);
    const [copied, setCopied] = useState(false);
    const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

    const loadStatus = useCallback(async () => {
        setLoading(true);
        try {
            const res = await invoke<AcpStatus | null>('get_acp_status');
            if (!res || typeof res !== 'object') {
                setStatus(null);
                setLoadError('Invalid ACP status response');
                return;
            }
            setStatus({ ...res, models: Array.isArray(res.models) ? res.models : [] });
            setLoadError(null);
        } catch (error) {
            setStatus(null);
            setLoadError(error instanceof Error ? error.message : String(error));
        } finally {
            setLoading(false);
        }
    }, []);

    useEffect(() => {
        void loadStatus();
    }, [loadStatus, enabled]);

    useEffect(() => {
        return () => {
            if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
        };
    }, []);

    const badgeKind = resolveAcpBadgeKind(enabled, status, loadError);
    const loginCommand = enabled ? status?.login_command : null;
    const errorMessage = loadError || (!loginCommand && status?.error?.trim() ? status.error : null);

    const handleCopyLogin = async () => {
        if (!loginCommand) return;
        const ok = await copyToClipboard(loginCommand);
        if (ok) {
            setCopied(true);
            if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
            copyTimerRef.current = setTimeout(() => setCopied(false), 2000);
        }
    };

    return (
        <div className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2.5">
                    {loading && !status && !loadError ? (
                        <span className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium border bg-gray-100 text-gray-500 border-gray-200 dark:bg-base-200 dark:text-gray-400 dark:border-base-300">
                            {t('common.loading')}
                        </span>
                    ) : (
                        <span className={cn('inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium border', BADGE_CLASS[badgeKind])}>
                            {t(`proxy.config.acp.status_${badgeKind}`)}
                        </span>
                    )}
                    {status?.agy_version && (
                        <span className="text-xs font-mono text-gray-500 dark:text-gray-400">
                            {t('proxy.config.acp.version_label')}: {status.agy_version}
                        </span>
                    )}
                    {status && status.models.length > 0 && (
                        <span
                            className="text-xs text-gray-500 dark:text-gray-400"
                            title={status.models.join(', ')}
                        >
                            {t('proxy.config.acp.models_count', { count: status.models.length })}
                        </span>
                    )}
                </div>
                <button
                    type="button"
                    className="btn btn-ghost btn-sm gap-1.5"
                    disabled={loading}
                    onClick={() => { void loadStatus(); }}
                >
                    <RefreshCw size={14} aria-hidden="true" className={loading ? 'animate-spin' : ''} />
                    {t('common.refresh')}
                </button>
            </div>

            {errorMessage && (
                <p className="text-xs text-rose-600 dark:text-rose-400 break-words">{errorMessage}</p>
            )}

            <p className="text-xs text-gray-600 dark:text-gray-300 leading-relaxed">
                {t('proxy.config.acp.single_account_hint')}
            </p>

            {enabled && (
                <div className="grid grid-cols-1 md:grid-cols-2 gap-4 pt-1">
                    <div>
                        <label className="block text-xs font-medium text-gray-700 dark:text-gray-300 mb-1.5">
                            {t('proxy.config.acp.agy_path_label')}
                        </label>
                        <input
                            type="text"
                            value={agyPath}
                            onChange={(e) => onChange({ agy_path: e.target.value })}
                            placeholder={t('proxy.config.acp.agy_path_placeholder')}
                            className="w-full px-3 py-1.5 border border-gray-300 dark:border-base-300 rounded-lg bg-white dark:bg-base-200 text-xs font-mono text-gray-900 dark:text-base-content focus:ring-2 focus:ring-blue-500/20 focus:border-blue-500 outline-none"
                        />
                        <p className="mt-1 text-[11px] text-gray-500 dark:text-gray-400">
                            {t('proxy.config.acp.agy_path_hint')}
                        </p>
                    </div>
                    <div>
                        <label className="block text-xs font-medium text-gray-700 dark:text-gray-300 mb-1.5">
                            {t('proxy.config.acp.gemini_dir_label')}
                        </label>
                        <input
                            type="text"
                            value={geminiDir}
                            onChange={(e) => onChange({ gemini_dir: e.target.value })}
                            placeholder={t('proxy.config.acp.gemini_dir_placeholder')}
                            className="w-full px-3 py-1.5 border border-gray-300 dark:border-base-300 rounded-lg bg-white dark:bg-base-200 text-xs font-mono text-gray-900 dark:text-base-content focus:ring-2 focus:ring-blue-500/20 focus:border-blue-500 outline-none"
                        />
                        <p className="mt-1 text-[11px] text-gray-500 dark:text-gray-400">
                            {t('proxy.config.acp.gemini_dir_hint')}
                        </p>
                    </div>
                </div>
            )}

            {loginCommand && (
                <div className="p-3 rounded-lg bg-amber-50/60 dark:bg-amber-900/10 border border-amber-200/70 dark:border-amber-800/30 space-y-2">
                    <div className="text-xs font-semibold text-amber-800 dark:text-amber-300">
                        {t('proxy.config.acp.login_title')}
                    </div>
                    <div className="flex items-center gap-2">
                        <code className="flex-1 min-w-0 overflow-x-auto whitespace-nowrap px-2.5 py-1.5 rounded-lg bg-white dark:bg-base-200 border border-gray-200 dark:border-base-300 text-xs font-mono text-gray-800 dark:text-gray-100">
                            {loginCommand}
                        </code>
                        <button
                            type="button"
                            className="btn btn-ghost btn-sm gap-1.5 shrink-0"
                            onClick={() => { void handleCopyLogin(); }}
                        >
                            {copied ? <Check size={14} className="text-emerald-500" /> : <Copy size={14} />}
                            {t('common.copy')}
                        </button>
                    </div>
                </div>
            )}

            <p className="text-xs text-blue-600 dark:text-blue-400 font-medium">
                {t('proxy.config.acp.restart_hint')}
            </p>
        </div>
    );
}

export default AcpUpstreamSettings;
