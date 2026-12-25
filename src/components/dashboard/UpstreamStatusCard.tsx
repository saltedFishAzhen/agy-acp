import { Terminal, Zap } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { AcpStatus } from '../../types/config';
import { resolveAcpBadgeKind } from '../../utils/acp';
import { AcpStatusBadge } from './AcpStatusBadge';
import { CopyButton } from './CopyButton';

interface UpstreamStatusCardProps {
    status: AcpStatus | null;
    loading: boolean;
    loadError: string | null;
}

export function UpstreamStatusCard({ status, loading, loadError }: UpstreamStatusCardProps) {
    const { t } = useTranslation();
    const badgeKind = resolveAcpBadgeKind(status, loadError);
    const initialLoading = loading && !status && !loadError;
    const loginCommand = status?.login_command?.trim() || '';
    const errorMessage = loadError || status?.error?.trim() || '';
    const modelsCount = status?.models?.length ?? 0;

    return (
        <section className="bg-white dark:bg-[#15161b] rounded-2xl p-4 sm:p-5 shadow-sm dark:shadow-xl dark:shadow-black/40 border border-gray-100 dark:border-white/[0.10] flex flex-col">
            <div className="flex flex-wrap items-center justify-between gap-2 mb-4">
                <div className="flex items-center gap-2 min-w-0">
                    <div className="p-1.5 rounded-lg bg-indigo-50 dark:bg-indigo-500/15 text-indigo-600 dark:text-indigo-400">
                        <Zap className="w-4 h-4" aria-hidden="true" />
                    </div>
                    <h2 className="text-sm font-bold text-gray-900 dark:text-zinc-100 truncate">
                        {t('dashboard.upstream_status', '上游状态')}
                    </h2>
                </div>
                <AcpStatusBadge kind={badgeKind} loading={initialLoading} />
            </div>

            {initialLoading ? (
                <div className="space-y-3 flex-1" aria-busy="true">
                    <div className="h-4 w-2/3 rounded bg-gray-100 dark:bg-white/10 animate-pulse" />
                    <div className="h-4 w-1/3 rounded bg-gray-100 dark:bg-white/10 animate-pulse" />
                    <div className="h-16 w-full rounded-xl bg-gray-100 dark:bg-white/10 animate-pulse" />
                </div>
            ) : (
                <div className="space-y-3 flex-1">
                    <div className="flex flex-wrap items-center gap-x-5 gap-y-1.5 text-xs text-gray-600 dark:text-zinc-400">
                        <span className="inline-flex items-center gap-1.5 min-w-0">
                            <span>{t('proxy.config.acp.version_label')}:</span>
                            <span className="font-mono font-semibold text-gray-900 dark:text-zinc-100 break-all" dir="ltr">
                                {status?.agy_version || '-'}
                            </span>
                        </span>
                        <span>{t('proxy.config.acp.models_count', { count: modelsCount })}</span>
                    </div>

                    {badgeKind === 'not_logged_in' && loginCommand && (
                        <div className="rounded-xl border border-amber-200/80 bg-amber-50/70 dark:bg-amber-500/10 dark:border-amber-500/30 p-3.5 space-y-2.5">
                            <div className="flex items-start gap-2 text-amber-900 dark:text-amber-200">
                                <Terminal className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
                                <div className="min-w-0">
                                    <p className="text-xs font-bold">{t('proxy.config.acp.login_title')}</p>
                                    <p className="text-[11px] leading-relaxed opacity-90 mt-0.5">
                                        {t('dashboard.login_hint', '在终端执行以下命令完成登录，登录完成后点击页面右上角的刷新按钮。')}
                                    </p>
                                </div>
                            </div>
                            <div className="flex items-center gap-2 rounded-lg bg-white dark:bg-black/30 border border-amber-200/60 dark:border-white/10 px-2.5 py-2">
                                <code dir="ltr" className="flex-1 min-w-0 font-mono text-xs text-left text-gray-900 dark:text-zinc-100 whitespace-pre-wrap break-all">
                                    {loginCommand}
                                </code>
                                <CopyButton
                                    text={loginCommand}
                                    label={t('common.copy')}
                                    title={t('dashboard.copy_login_command', '复制登录命令')}
                                />
                            </div>
                        </div>
                    )}

                    {badgeKind === 'not_logged_in' && !loginCommand && (
                        <p className="text-xs text-amber-700 dark:text-amber-300 bg-amber-50 dark:bg-amber-500/10 rounded-xl p-3">
                            {t('dashboard.not_logged_in_no_cmd', 'agy 当前未登录，请在运行环境的终端中登录后点击刷新。')}
                        </p>
                    )}

                    {errorMessage && (
                        <div className="rounded-xl border border-rose-200 bg-rose-50/70 dark:bg-rose-500/10 dark:border-rose-500/30 p-3 space-y-1">
                            <p className="text-xs font-bold text-rose-700 dark:text-rose-300">{t('common.error')}</p>
                            <p dir="auto" className="text-xs leading-relaxed text-rose-600 dark:text-rose-300 whitespace-pre-wrap break-words">
                                {errorMessage}
                            </p>
                        </div>
                    )}

                    {badgeKind === 'running' && (
                        <p className="text-xs text-emerald-700 dark:text-emerald-300 bg-emerald-50/70 dark:bg-emerald-500/10 rounded-xl px-3 py-2.5">
                            {t('dashboard.upstream_ready_hint', 'agy 上游已就绪，可直接通过反代服务调用模型。')}
                        </p>
                    )}
                </div>
            )}
        </section>
    );
}
