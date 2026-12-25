import { Check, Layers, Search } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { copyToClipboard } from '../../utils/clipboard';
import { cn } from '../../utils/cn';
import { filterModels } from './overviewUtils';

interface AvailableModelsCardProps {
    models: string[];
    loading: boolean;
}

export function AvailableModelsCard({ models, loading }: AvailableModelsCardProps) {
    const { t } = useTranslation();
    const [query, setQuery] = useState('');
    const [copiedModel, setCopiedModel] = useState<string | null>(null);
    const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

    useEffect(() => () => {
        if (timerRef.current) clearTimeout(timerRef.current);
    }, []);

    const visibleModels = useMemo(() => filterModels(models, query), [models, query]);

    const handleCopy = async (model: string) => {
        const ok = await copyToClipboard(model);
        if (!ok) return;
        setCopiedModel(model);
        if (timerRef.current) clearTimeout(timerRef.current);
        timerRef.current = setTimeout(() => setCopiedModel(null), 1500);
    };

    return (
        <section className="bg-white dark:bg-[#15161b] rounded-2xl p-4 sm:p-5 shadow-sm dark:shadow-xl dark:shadow-black/40 border border-gray-100 dark:border-white/[0.10] flex flex-col min-w-0">
            <div className="flex items-center justify-between gap-2 mb-3">
                <div className="flex items-center gap-2 min-w-0">
                    <div className="p-1.5 rounded-lg bg-purple-50 dark:bg-purple-500/15 text-purple-600 dark:text-purple-400">
                        <Layers className="w-4 h-4" aria-hidden="true" />
                    </div>
                    <h2 className="text-sm font-bold text-gray-900 dark:text-zinc-100 truncate">
                        {t('dashboard.available_models', '可用模型')}
                    </h2>
                </div>
                <span className="px-2 py-0.5 rounded-full text-[11px] font-mono font-bold bg-gray-100 dark:bg-white/10 text-gray-700 dark:text-zinc-200">
                    {models.length}
                </span>
            </div>

            <div className="relative mb-3">
                <Search className="w-3.5 h-3.5 text-gray-400 absolute start-3 top-1/2 -translate-y-1/2 pointer-events-none" aria-hidden="true" />
                <input
                    type="search"
                    value={query}
                    onChange={e => setQuery(e.target.value)}
                    placeholder={t('token_stats.search_model')}
                    aria-label={t('token_stats.search_model')}
                    className="w-full rounded-xl border border-gray-200 dark:border-white/10 bg-gray-50 dark:bg-white/[0.04] ps-9 pe-3 py-2 text-xs text-gray-900 dark:text-zinc-100 placeholder:text-gray-400 dark:placeholder:text-zinc-500 focus:outline-none focus:ring-2 focus:ring-blue-500"
                />
            </div>

            {loading && models.length === 0 ? (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                    {Array.from({ length: 6 }).map((_, i) => (
                        <div key={i} className="h-8 rounded-lg bg-gray-100 dark:bg-white/[0.05] animate-pulse" />
                    ))}
                </div>
            ) : models.length === 0 ? (
                <p className="text-xs text-gray-500 dark:text-zinc-400 py-6 text-center">
                    {t('dashboard.no_models_available', '上游暂未返回可用模型，请确认 agy 已登录并点击刷新。')}
                </p>
            ) : visibleModels.length === 0 ? (
                <p className="text-xs text-gray-500 dark:text-zinc-400 py-6 text-center">
                    {t('dashboard.no_matching_models', '没有匹配的模型')}
                </p>
            ) : (
                <div className="max-h-72 overflow-y-auto overflow-x-hidden pe-1 -me-1 grid grid-cols-1 sm:grid-cols-2 gap-1.5 content-start">
                    {visibleModels.map(model => {
                        const isCopied = copiedModel === model;
                        return (
                            <button
                                key={model}
                                type="button"
                                onClick={() => void handleCopy(model)}
                                title={`${model} — ${t('common.click_to_copy', '点击复制')}`}
                                className={cn(
                                    'flex items-center justify-between gap-2 rounded-lg px-2.5 py-2 text-start transition-colors cursor-pointer border min-w-0 group',
                                    isCopied
                                        ? 'bg-emerald-50 border-emerald-200 dark:bg-emerald-500/10 dark:border-emerald-500/40'
                                        : 'bg-gray-50/80 hover:bg-blue-50/70 border-gray-100 dark:bg-white/[0.03] dark:hover:bg-white/[0.07] dark:border-white/[0.06] dark:hover:border-blue-500/30'
                                )}
                            >
                                <code dir="ltr" className="font-mono text-xs text-gray-800 dark:text-zinc-200 truncate min-w-0">
                                    {model}
                                </code>
                                {isCopied
                                    ? <Check className="w-3.5 h-3.5 text-emerald-500 shrink-0" aria-hidden="true" />
                                    : <span className="text-[10px] text-gray-400 opacity-0 group-hover:opacity-100 shrink-0">{t('common.copy')}</span>}
                            </button>
                        );
                    })}
                </div>
            )}
        </section>
    );
}
