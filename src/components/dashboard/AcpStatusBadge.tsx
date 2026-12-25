import { useTranslation } from 'react-i18next';
import type { AcpBadgeKind } from '../../utils/acp';
import { cn } from '../../utils/cn';

const BADGE_CLASS: Record<AcpBadgeKind, string> = {
    running: 'bg-emerald-50 text-emerald-700 border-emerald-200 dark:bg-emerald-500/15 dark:text-emerald-300 dark:border-emerald-500/30',
    not_logged_in: 'bg-amber-50 text-amber-700 border-amber-200 dark:bg-amber-500/15 dark:text-amber-300 dark:border-amber-500/30',
    error: 'bg-rose-50 text-rose-700 border-rose-200 dark:bg-rose-500/15 dark:text-rose-300 dark:border-rose-500/30',
};

const DOT_CLASS: Record<AcpBadgeKind, string> = {
    running: 'bg-emerald-500',
    not_logged_in: 'bg-amber-500',
    error: 'bg-rose-500',
};

export function AcpStatusBadge({
    kind,
    loading = false,
    compact = false,
}: {
    kind: AcpBadgeKind;
    loading?: boolean;
    compact?: boolean;
}) {
    const { t } = useTranslation();
    const showLoading = loading && kind !== 'running';

    return (
        <span
            className={cn(
                'inline-flex items-center gap-1.5 rounded-full font-semibold border whitespace-nowrap',
                compact ? 'px-2 py-0.5 text-[10px]' : 'px-2.5 py-0.5 text-xs',
                showLoading
                    ? 'bg-gray-100 text-gray-500 border-gray-200 dark:bg-white/10 dark:text-zinc-400 dark:border-white/10'
                    : BADGE_CLASS[kind]
            )}
        >
            <span
                className={cn(
                    'rounded-full shrink-0',
                    compact ? 'w-1.5 h-1.5' : 'w-2 h-2',
                    showLoading ? 'bg-gray-400 animate-pulse' : DOT_CLASS[kind]
                )}
                aria-hidden="true"
            />
            {showLoading ? t('common.loading') : t(`proxy.config.acp.status_${kind}`)}
        </span>
    );
}
