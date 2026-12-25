import { Network, Play, Square } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { cn } from '../../utils/cn';
import { CopyButton } from './CopyButton';
import type { ProxyStatusInfo } from './useDashboardData';

interface ProxyServiceCardProps {
    proxyStatus: ProxyStatusInfo | null;
    loading: boolean;
    error: string | null;
    actionLoading: boolean;
    onToggle: () => void;
}

export function ProxyServiceCard({
    proxyStatus,
    loading,
    error,
    actionLoading,
    onToggle,
}: ProxyServiceCardProps) {
    const { t } = useTranslation();
    const running = !!proxyStatus?.running;
    const baseUrl = proxyStatus?.base_url || (proxyStatus?.port ? `http://127.0.0.1:${proxyStatus.port}` : '');
    const initialLoading = loading && !proxyStatus;

    return (
        <section className="bg-white dark:bg-[#15161b] rounded-2xl p-4 sm:p-5 shadow-sm dark:shadow-xl dark:shadow-black/40 border border-gray-100 dark:border-white/[0.10] flex flex-col">
            <div className="flex flex-wrap items-center justify-between gap-2 mb-4">
                <div className="flex items-center gap-2 min-w-0">
                    <div className="p-1.5 rounded-lg bg-blue-50 dark:bg-blue-500/15 text-blue-600 dark:text-blue-400">
                        <Network className="w-4 h-4" aria-hidden="true" />
                    </div>
                    <h2 className="text-sm font-bold text-gray-900 dark:text-zinc-100 truncate">
                        {t('proxy.title')}
                    </h2>
                </div>
                {initialLoading ? (
                    <span className="px-2.5 py-0.5 rounded-full text-xs font-semibold bg-gray-100 text-gray-500 dark:bg-white/10 dark:text-zinc-400">
                        {t('common.loading')}
                    </span>
                ) : (
                    <span
                        className={cn(
                            'inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-semibold border',
                            running
                                ? 'bg-emerald-50 text-emerald-700 border-emerald-200 dark:bg-emerald-500/15 dark:text-emerald-300 dark:border-emerald-500/30'
                                : 'bg-gray-100 text-gray-600 border-gray-200 dark:bg-white/10 dark:text-zinc-300 dark:border-white/10'
                        )}
                    >
                        <span className={cn('w-2 h-2 rounded-full', running ? 'bg-emerald-500' : 'bg-gray-400')} />
                        {running ? t('proxy.status.running') : t('proxy.status.stopped')}
                    </span>
                )}
            </div>

            <div className="space-y-3 flex-1 flex flex-col justify-between">
                <div className="space-y-3">
                    <div>
                        <p className="text-[11px] text-gray-500 dark:text-zinc-400 mb-1.5">{t('dashboard.proxy_address', '服务地址')}</p>
                        <div className="flex items-center gap-2 rounded-xl bg-gray-50 dark:bg-black/25 border border-gray-100 dark:border-white/[0.08] px-3 py-2">
                            <code dir="ltr" className="flex-1 min-w-0 font-mono text-xs text-left text-gray-800 dark:text-zinc-100 truncate" title={baseUrl || undefined}>
                                {baseUrl || (proxyStatus?.port ? String(proxyStatus.port) : '-')}
                            </code>
                            {baseUrl && <CopyButton text={baseUrl} title={t('common.copy_to_clipboard')} />}
                        </div>
                    </div>

                    {error && (
                        <p dir="auto" className="text-xs text-rose-600 dark:text-rose-400 bg-rose-50 dark:bg-rose-500/10 rounded-xl px-3 py-2 break-words">
                            {error}
                        </p>
                    )}
                </div>

                <div className="pt-3 flex items-center justify-between gap-3">
                    <span className="text-[11px] text-gray-500 dark:text-zinc-400 truncate">
                        {running ? t('dashboard.proxy_running_tip', '客户端可将 Base URL 指向此地址') : t('dashboard.proxy_stopped_tip', '服务未运行，启动后客户端才能调用')}
                    </span>
                    <button
                        type="button"
                        onClick={onToggle}
                        disabled={actionLoading}
                        className={cn(
                            'inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-xl text-xs font-semibold transition-colors cursor-pointer shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500',
                            running
                                ? 'bg-gray-100 hover:bg-gray-200 text-gray-800 dark:bg-white/10 dark:hover:bg-white/15 dark:text-zinc-100'
                                : 'bg-blue-600 hover:bg-blue-700 text-white shadow-sm',
                            actionLoading && 'opacity-70 cursor-not-allowed'
                        )}
                    >
                        {running ? <Square className="w-3.5 h-3.5" aria-hidden="true" /> : <Play className="w-3.5 h-3.5" aria-hidden="true" />}
                        <span>
                            {actionLoading
                                ? t('proxy.status.processing')
                                : running
                                    ? t('proxy.action.stop')
                                    : t('proxy.action.start')}
                        </span>
                    </button>
                </div>
            </div>
        </section>
    );
}
