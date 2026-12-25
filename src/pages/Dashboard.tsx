import { motion } from 'framer-motion';
import { Activity, ArrowRight, BarChart3, Network, RefreshCw } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import { showToast } from '../components/common/ToastContainer';
import { useDashboardData } from '../components/dashboard/useDashboardData';
import { UpstreamStatusCard } from '../components/dashboard/UpstreamStatusCard';
import { ProxyServiceCard } from '../components/dashboard/ProxyServiceCard';
import { UsageOverviewCard } from '../components/dashboard/UsageOverviewCard';
import { AvailableModelsCard } from '../components/dashboard/AvailableModelsCard';

function Dashboard() {
    const { t } = useTranslation();
    const navigate = useNavigate();
    const data = useDashboardData();

    const handleRefresh = () => {
        void data.refreshAll();
    };

    const handleToggleProxy = async () => {
        const result = await data.toggleProxy();
        if (!result.ok) {
            if (result.error) {
                showToast(t('proxy.dialog.operate_failed', { error: result.error }), 'error');
            }
        }
    };

    const quickLinks = [
        { path: '/api-proxy', label: t('nav.proxy'), icon: Network, color: 'text-blue-600 dark:text-blue-400 bg-blue-50 dark:bg-blue-500/15' },
        { path: '/monitor', label: t('nav.call_records'), icon: Activity, color: 'text-emerald-600 dark:text-emerald-400 bg-emerald-50 dark:bg-emerald-500/15' },
        { path: '/token-stats', label: t('nav.token_stats'), icon: BarChart3, color: 'text-purple-600 dark:text-purple-400 bg-purple-50 dark:bg-purple-500/15' },
    ];

    return (
        <div className="h-full w-full overflow-y-auto overflow-x-hidden">
            <motion.div
                initial={{ opacity: 0, y: 4 }}
                animate={{ opacity: 1, y: 0 }}
                transition={{ duration: 0.15 }}
                className="p-4 sm:p-5 space-y-4 max-w-7xl mx-auto"
            >
                <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                        <h1 className="text-xl sm:text-2xl font-bold text-gray-900 dark:text-base-content">
                            {t('dashboard.overview_title', '网关概览')}
                        </h1>
                        <p className="text-xs text-gray-500 dark:text-zinc-400 mt-0.5">
                            {t('dashboard.overview_subtitle', '查看 ACP 上游登录状态、反代服务与模型用量')}
                        </p>
                    </div>
                    <button
                        type="button"
                        onClick={handleRefresh}
                        disabled={data.refreshing}
                        className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl bg-blue-600 hover:bg-blue-700 text-white text-xs font-semibold shadow-sm transition-colors cursor-pointer disabled:opacity-70 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
                    >
                        <RefreshCw className={`w-3.5 h-3.5 ${data.refreshing ? 'animate-spin' : ''}`} aria-hidden="true" />
                        <span>{data.refreshing ? t('dashboard.refreshing') : t('common.refresh')}</span>
                    </button>
                </div>

                <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 items-stretch">
                    <UpstreamStatusCard
                        status={data.acpStatus}
                        loading={data.acpLoading}
                        loadError={data.acpLoadError}
                    />
                    <ProxyServiceCard
                        proxyStatus={data.proxyStatus}
                        loading={data.proxyStatusLoading}
                        error={data.proxyStatusError}
                        actionLoading={data.proxyActionLoading}
                        onToggle={() => void handleToggleProxy()}
                    />
                </div>

                <UsageOverviewCard
                    usageRange={data.usageRange}
                    onRangeChange={data.setUsageRange}
                    summary={data.summary}
                    summaryLoading={data.summaryLoading}
                    summaryError={data.summaryError}
                    proxyStats={data.proxyStats}
                    proxyStatsError={data.proxyStatsError}
                    modelsStats={data.modelsStats}
                    modelsLoading={data.modelsLoading}
                    modelsError={data.modelsError}
                />

                <div className="grid grid-cols-1 lg:grid-cols-3 gap-4 items-start">
                    <div className="lg:col-span-2 min-w-0">
                        <AvailableModelsCard
                            models={data.acpStatus?.models ?? []}
                            loading={data.acpLoading}
                        />
                    </div>

                    <section className="bg-white dark:bg-[#15161b] rounded-2xl p-4 sm:p-5 shadow-sm dark:shadow-xl dark:shadow-black/40 border border-gray-100 dark:border-white/[0.10] min-w-0">
                        <h2 className="text-sm font-bold text-gray-900 dark:text-zinc-100 mb-3">
                            {t('dashboard.quick_links', '快捷入口')}
                        </h2>
                        <div className="space-y-2">
                            {quickLinks.map(link => {
                                const Icon = link.icon;
                                return (
                                    <button
                                        key={link.path}
                                        type="button"
                                        onClick={() => navigate(link.path)}
                                        className="w-full flex items-center justify-between gap-3 rounded-xl border border-gray-100 dark:border-white/[0.06] bg-gray-50/70 hover:bg-blue-50/60 dark:bg-white/[0.03] dark:hover:bg-white/[0.07] px-3 py-2.5 transition-colors cursor-pointer group"
                                    >
                                        <span className="flex items-center gap-2.5 min-w-0">
                                            <span className={`p-1.5 rounded-lg shrink-0 ${link.color}`}>
                                                <Icon className="w-4 h-4" aria-hidden="true" />
                                            </span>
                                            <span className="text-xs font-semibold text-gray-800 dark:text-zinc-100 truncate">
                                                {link.label}
                                            </span>
                                        </span>
                                        <ArrowRight className="w-3.5 h-3.5 text-gray-400 group-hover:text-blue-500 transition-colors shrink-0 rtl:rotate-180" aria-hidden="true" />
                                    </button>
                                );
                            })}
                        </div>
                    </section>
                </div>
            </motion.div>
        </div>
    );
}

export default Dashboard;
