import { useEffect, useRef, useState } from 'react';
import { Check, Copy } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { copyToClipboard } from '../../utils/clipboard';
import { cn } from '../../utils/cn';

interface CopyButtonProps {
    text: string;
    label?: string;
    title?: string;
    className?: string;
}

export function CopyButton({ text, label, title, className }: CopyButtonProps) {
    const { t } = useTranslation();
    const [copied, setCopied] = useState(false);
    const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

    useEffect(() => () => {
        if (timerRef.current) clearTimeout(timerRef.current);
    }, []);

    const handleCopy = async () => {
        if (!text) return;
        const ok = await copyToClipboard(text);
        if (!ok) return;
        setCopied(true);
        if (timerRef.current) clearTimeout(timerRef.current);
        timerRef.current = setTimeout(() => setCopied(false), 1500);
    };

    return (
        <button
            type="button"
            onClick={(e) => {
                e.stopPropagation();
                void handleCopy();
            }}
            disabled={!text}
            title={title || t('common.copy')}
            aria-label={title || t('common.copy')}
            className={cn(
                'inline-flex shrink-0 items-center gap-1 rounded-lg px-2 py-1 text-xs font-medium transition-colors cursor-pointer',
                'text-gray-600 hover:text-gray-900 hover:bg-black/[0.05] dark:text-zinc-300 dark:hover:text-white dark:hover:bg-white/10',
                'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 disabled:opacity-40 disabled:cursor-not-allowed',
                className
            )}
        >
            {copied
                ? <Check className="w-3.5 h-3.5 text-emerald-500" aria-hidden="true" />
                : <Copy className="w-3.5 h-3.5" aria-hidden="true" />}
            {label && <span>{label}</span>}
        </button>
    );
}
