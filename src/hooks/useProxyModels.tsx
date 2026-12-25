import { useMemo, useEffect, useState } from 'react';
import { MODEL_CONFIG } from '../config/modelConfig';
import { useAcpStore } from '../stores/useAcpStore';
import { useConfigStore } from '../stores/useConfigStore';
import { buildProxyModels } from './proxyModelList';
import { Bot } from 'lucide-react';
import { Gemini, Claude, OpenAI } from '@lobehub/icons';
import { request } from '../utils/request';

export function getModelIcon(id: string, group?: string): React.ReactNode {
    const idLower = (id || '').toLowerCase().trim();
    const groupLower = (group || '').toLowerCase().trim();

    const cfgEntry = Object.entries(MODEL_CONFIG).find(
        ([cfgId, cfg]) => cfgId.toLowerCase() === idLower || cfg.protectedKey?.toLowerCase() === idLower
    );
    if (cfgEntry?.[1]?.Icon) {
        const CfgIcon = cfgEntry[1].Icon;
        return <CfgIcon size={16} />;
    }

    if (
        idLower.includes('gemini') ||
        groupLower.includes('gemini') ||
        idLower.includes('neon') ||
        idLower.includes('hydrogen') ||
        idLower.includes('argon') ||
        idLower.includes('orchestrator') ||
        idLower.includes('carbon')
    ) {
        return <Gemini.Color size={16} />;
    }

    if (idLower.includes('claude') || groupLower.includes('claude')) {
        return <Claude.Color size={16} />;
    }

    if (idLower.includes('gpt') || groupLower.includes('openai') || groupLower.includes('other')) {
        return <OpenAI.Avatar size={16} />;
    }

    return <Bot size={16} className="text-blue-400" />;
}

export interface CanonicalFamilyDto {
    canonical_id: string;
    display_name: string;
    match_ids: string[];
}

export const useProxyModels = () => {
    const acpModels = useAcpStore(state => state.status?.models);
    const fetchAcpStatus = useAcpStore(state => state.fetchStatus);
    const customMapping = useConfigStore(state => state.config?.proxy.custom_mapping);
    const [canonicalFamilies, setCanonicalFamilies] = useState<CanonicalFamilyDto[]>([]);

    useEffect(() => {
        fetchAcpStatus();

        let cancelled = false;
        request<CanonicalFamilyDto[]>('get_canonical_families')
            .then(data => {
                if (!cancelled && data) {
                    setCanonicalFamilies(data);
                }
            })
            .catch(err => console.error('Failed to fetch canonical families:', err));

        return () => { cancelled = true; };
    }, [fetchAcpStatus]);

    const models = useMemo(() => {
        return buildProxyModels({
            agyModels: acpModels || [],
            customMapping,
            fallbackModelIds: Object.keys(MODEL_CONFIG),
        }).map(item => ({
            ...item,
            icon: getModelIcon(item.id, item.group),
        }));
    }, [acpModels, customMapping]);

    return { models, canonicalFamilies };
};
