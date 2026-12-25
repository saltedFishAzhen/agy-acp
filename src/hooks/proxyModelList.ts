/**
 * 由 ACP 模型目录构建前端模型列表的纯逻辑（无 React / icons 依赖，可在 Node 下直接测试）。
 */

export const IMAGE_MODEL_ID = 'gemini-3.1-flash-image';

const ALIAS_TO_CANONICAL: Record<string, { id: string; group: string }> = {
    // Gemini 4 系列 (Neon / Carbon / Argon / Hydrogen + Orchestrators)
    'gemini-4-neon': { id: 'gemini-4-neon', group: 'Gemini 4' },
    'gemini-4-neon-xhigh': { id: 'gemini-4-neon-xhigh', group: 'Gemini 4' },
    'gemini-4-neon-high': { id: 'gemini-4-neon-high', group: 'Gemini 4' },
    'gemini-4-neon-medium': { id: 'gemini-4-neon-medium', group: 'Gemini 4' },
    'gemini-4-neon-low': { id: 'gemini-4-neon-low', group: 'Gemini 4' },
    'gemini-pro-orchestrator-neon': { id: 'gemini-pro-orchestrator-neon', group: 'Gemini 4' },

    'gemini-4-carbon': { id: 'gemini-4-carbon', group: 'Gemini 4' },
    'gemini-4-carbon-xhigh': { id: 'gemini-4-carbon-xhigh', group: 'Gemini 4' },
    'gemini-4-carbon-high': { id: 'gemini-4-carbon-high', group: 'Gemini 4' },
    'gemini-4-carbon-medium': { id: 'gemini-4-carbon-medium', group: 'Gemini 4' },
    'gemini-4-carbon-low': { id: 'gemini-4-carbon-low', group: 'Gemini 4' },
    'gemini-pro-orchestrator': { id: 'gemini-pro-orchestrator', group: 'Gemini 4' },

    'gemini-4-argon': { id: 'gemini-4-argon', group: 'Gemini 4' },
    'gemini-4-argon-xhigh': { id: 'gemini-4-argon-xhigh', group: 'Gemini 4' },
    'gemini-4-argon-high': { id: 'gemini-4-argon-high', group: 'Gemini 4' },
    'gemini-4-argon-medium': { id: 'gemini-4-argon-medium', group: 'Gemini 4' },
    'gemini-4-argon-low': { id: 'gemini-4-argon-low', group: 'Gemini 4' },
    'gemini-pro-orchestrator-argon': { id: 'gemini-pro-orchestrator-argon', group: 'Gemini 4' },
    'gemini-pro-orchestrator-g1-pro': { id: 'gemini-pro-orchestrator-g1-pro', group: 'Gemini 4' },

    'gemini-4-hydrogen': { id: 'gemini-4-hydrogen', group: 'Gemini 4' },
    'gemini-4-hydrogen-xhigh': { id: 'gemini-4-hydrogen-xhigh', group: 'Gemini 4' },
    'gemini-4-hydrogen-high': { id: 'gemini-4-hydrogen-high', group: 'Gemini 4' },
    'gemini-4-hydrogen-medium': { id: 'gemini-4-hydrogen-medium', group: 'Gemini 4' },
    'gemini-4-hydrogen-low': { id: 'gemini-4-hydrogen-low', group: 'Gemini 4' },
    'gemini-4-hydrogen-tiered-xhigh': { id: 'gemini-4-hydrogen-tiered-xhigh', group: 'Gemini 4' },
    'gemini-4-hydrogen-tiered-high': { id: 'gemini-4-hydrogen-tiered-high', group: 'Gemini 4' },
    'gemini-4-hydrogen-sonar': { id: 'gemini-4-hydrogen-sonar', group: 'Gemini 4' },

    // Gemini 3.8
    'gemini-3.8-flash': { id: 'gemini-3.8-flash', group: 'Gemini 3' },
    'gemini-3.8-flash-tiered': { id: 'gemini-3.8-flash-tiered', group: 'Gemini 3' },
    'gemini-3.8-flash-high': { id: 'gemini-3.8-flash-high', group: 'Gemini 3' },
    'gemini-3.8-flash-medium': { id: 'gemini-3.8-flash-medium', group: 'Gemini 3' },
    'gemini-3.8-flash-low': { id: 'gemini-3.8-flash-low', group: 'Gemini 3' },

    // Gemini 3.1 / 3.5 Lite & Pro & Image
    'gemini-3.1-pro': { id: 'gemini-3.1-pro', group: 'Gemini 3' },
    'gemini-3.1-pro-high': { id: 'gemini-3.1-pro-high', group: 'Gemini 3' },
    'gemini-3.1-pro-low': { id: 'gemini-3.1-pro-low', group: 'Gemini 3' },
    'gemini-3.5-flash-lite': { id: 'gemini-3.5-flash-lite', group: 'Gemini 3' },
    'gemini-3.1-flash-lite': { id: 'gemini-3.1-flash-lite', group: 'Gemini 3' },
    'gemini-flash-lite': { id: 'gemini-3.1-flash-lite', group: 'Gemini 3' },
    'gemini-3.1-flash-image': { id: 'gemini-3.1-flash-image', group: 'Gemini 3' },
    'gemini-3-pro-image': { id: 'gemini-3-pro-image', group: 'Gemini 3' },

    // Claude 5.5 & 4.6
    'claude-opus-5-5': { id: 'claude-opus-5-5', group: 'Claude' },
    'claude-opus-5-5-high': { id: 'claude-opus-5-5-high', group: 'Claude' },
    'claude-opus-5-5-medium': { id: 'claude-opus-5-5-medium', group: 'Claude' },
    'claude-opus-5-5-low': { id: 'claude-opus-5-5-low', group: 'Claude' },
    'claude-sonnet-5-5': { id: 'claude-sonnet-5-5', group: 'Claude' },
    'claude-sonnet-5-5-high': { id: 'claude-sonnet-5-5-high', group: 'Claude' },
    'claude-sonnet-5-5-medium': { id: 'claude-sonnet-5-5-medium', group: 'Claude' },
    'claude-sonnet-5-5-low': { id: 'claude-sonnet-5-5-low', group: 'Claude' },
    'claude-sonnet-4-6': { id: 'claude-sonnet-4-6', group: 'Claude' },
    'claude-opus-4-6': { id: 'claude-opus-4-6', group: 'Claude' },
    'claude-opus-4-6-thinking': { id: 'claude-opus-4-6-thinking', group: 'Claude' },

    // OpenAI
    'gpt-oss-120b': { id: 'gpt-oss-120b', group: 'Other' },
    'gpt-oss-120b-medium': { id: 'gpt-oss-120b-medium', group: 'Other' },
};

const TIER_SUFFIXES = ['-tiered', '-xhigh', '-high', '-medium', '-low', '-extra-low', '-thinking'];

export function isCompliantModel(key: string, activeFlashMinorFloor?: number): boolean {
    const m = key.toLowerCase().trim();
    if (
        !m ||
        m.includes('-disabled') ||
        m.endsWith('_disabled') ||
        m.startsWith('chat_') ||
        m.startsWith('tab_') ||
        m.includes('internal') ||
        m.includes('-exp') ||
        m.endsWith('-agent') ||
        m === 'gemini-3-flash' ||
        m === 'gemini-flash-worker-agy' ||
        m === 'gemini-3.1-flash-lite'
    ) {
        return false;
    }

    if (
        m === 'gemini-3.5-flash-lite' ||
        m === 'gemini-flash-lite' ||
        m === 'gemini-3.1-flash-image' ||
        m === 'gemini-3-pro-image'
    ) {
        return true;
    }

    if (
        m.includes('2.5') ||
        m.includes('2-5') ||
        m.includes('gemini-1.') ||
        m.includes('gemini-2.') ||
        m.includes('3.5-flash') ||
        m.includes('3.6-flash') ||
        m.includes('3.7-flash')
    ) {
        return false;
    }

    if (m.includes('claude')) {
        if ((m.startsWith('claude-sonnet-') || m.includes('-5-5')) && m.includes('thinking')) return false;

        const tokens = m.split(/[-_.]/);
        let detectedMajor: number | null = null;
        let detectedMinor = 0;
        let i = 0;
        while (i < tokens.length) {
            const tok = tokens[i];
            if (tok.length === 8 && (tok.startsWith('202') || tok.startsWith('201'))) {
                i++;
                continue;
            }
            const major = parseInt(tok, 10);
            if (!isNaN(major) && major < 1000) {
                detectedMajor = major;
                if (i + 1 < tokens.length) {
                    const nextTok = tokens[i + 1];
                    if (!(nextTok.length === 8 && (nextTok.startsWith('202') || nextTok.startsWith('201')))) {
                        const minor = parseInt(nextTok, 10);
                        if (!isNaN(minor) && minor < 1000) {
                            detectedMinor = minor;
                            i++;
                        }
                    }
                }
                break;
            }
            i++;
        }

        if (detectedMajor !== null) {
            if (m.includes('fable') || m.includes('mythos')) {
                return detectedMajor >= 5;
            }
            return detectedMajor > 4 || (detectedMajor === 4 && detectedMinor >= 6);
        }
        return false;
    }

    if (m.includes('lite') || m.includes('image')) {
        return true;
    }

    if (m.startsWith('gemini-3.') && m.includes('flash') && activeFlashMinorFloor !== undefined) {
        const match = m.match(/gemini-3\.(\d+)/);
        if (match && parseInt(match[1], 10) < activeFlashMinorFloor) {
            return false;
        }
    }

    return true;
}

export function inferProxyGroup(modelId: string): string {
    const s = modelId.trim().toLowerCase();
    if (s.includes('gemini')) {
        const m = s.match(/gemini[-_ ]*(\d+)(?:[._-](\d+))?/);
        const maj = m ? parseInt(m[1], 10) : 0;
        const min = m && m[2] ? parseInt(m[2], 10) : 0;
        if (maj >= 3) return `Gemini ${maj}`;
        if (maj === 2) return min >= 5 ? 'Gemini 2.5' : 'Gemini 2';
        return 'Gemini';
    }
    if (s.includes('claude') || s.includes('sonnet') || s.includes('opus') || s.includes('haiku')) {
        return 'Claude';
    }
    if (s.includes('gpt') || s.includes('openai') || s.includes('o1') || s.includes('o3') || s.includes('o4')) {
        return 'OpenAI';
    }
    return 'Other';
}

function groupPriority(group: string): number {
    const s = group.trim().toLowerCase();
    if (s.startsWith('gemini')) {
        const match = s.match(/gemini\s*(\d+(?:\.\d+)?)/);
        const ver = match ? parseFloat(match[1]) : 0;
        return Math.max(10, 100 - ver * 10);
    }
    if (s.includes('claude')) return 200;
    if (s.includes('openai') || s.includes('gpt')) return 300;
    return 500;
}

function extractVersion(id: string): [number, number] {
    const s = id.toLowerCase();
    if (s.includes('gemini-pro-orchestrator')) return [4, 0];
    if (s.includes('gpt-4o')) return [4, 5];
    if (s.includes('gpt-4')) return [4, 0];
    if (s.includes('gpt-3.5')) return [3, 5];
    const match = s.match(/(?:gemini|claude|opus|sonnet|haiku|gpt)[-_ ]*(\d+)[._-](\d+)/i)
        || s.match(/(\d+)[._-](\d+)/);
    if (match) return [parseInt(match[1], 10), parseInt(match[2], 10)];
    const single = s.match(/(?:gemini|claude|gpt)[-_ ]*(\d+)/i) || s.match(/(\d+)/);
    return single ? [parseInt(single[1], 10), 0] : [0, 0];
}

function tierPriority(id: string): number {
    const s = id.toLowerCase();
    let score = 0;
    if (s.includes('opus')) score += 50;
    else if (s.includes('pro')) score += 40;
    else if (s.includes('sonnet')) score += 30;
    else if (s.includes('flash')) score += 20;
    else if (s.includes('haiku')) score += 10;
    else if (s.includes('image')) score += 5;

    if (s.includes('high') || s.includes('agent')) score += 9;
    else if (s.includes('thinking')) score += 7;
    else if (s.includes('medium')) score += 5;
    else if (s.includes('tiered')) score += 3;
    else if (s.includes('low')) score += 1;
    else if (s.includes('lite')) score -= 5;
    return score;
}

export function compareProxyModels(a: { id: string; group?: string }, b: { id: string; group?: string }): number {
    const pa = groupPriority(a.group || inferProxyGroup(a.id));
    const pb = groupPriority(b.group || inferProxyGroup(b.id));
    if (pa !== pb) return pa - pb;
    const [majA, minA] = extractVersion(a.id);
    const [majB, minB] = extractVersion(b.id);
    if (majA !== majB) return majB - majA;
    if (minA !== minB) return minB - minA;
    const ta = tierPriority(a.id);
    const tb = tierPriority(b.id);
    if (ta !== tb) return tb - ta;
    return a.id.localeCompare(b.id);
}

export interface BuildProxyModelsOptions {
    agyModels: string[];
    customMapping?: Record<string, string>;
    fallbackModelIds?: string[];
}

export interface ProxyModelListItem {
    id: string;
    name: string;
    desc: string;
    group: string;
}

export function buildProxyModels(options: BuildProxyModelsOptions): ProxyModelListItem[] {
    const { agyModels, customMapping, fallbackModelIds = [] } = options;
    const normalizedAgy = Array.from(new Set(
        (Array.isArray(agyModels) ? agyModels : [])
            .map(m => (m || '').toLowerCase().trim())
            .filter(Boolean),
    ));

    let maxFlashMinor = 8;
    for (const id of normalizedAgy) {
        const match = id.match(/gemini-3\.(\d+)-flash/);
        if (match) {
            const minor = parseInt(match[1], 10);
            if (minor > maxFlashMinor) maxFlashMinor = minor;
        }
    }

    const byId = new Map<string, ProxyModelListItem>();
    const add = (rawId: string, explicitGroup?: string) => {
        const raw = rawId.toLowerCase().trim();
        if (!isCompliantModel(raw, maxFlashMinor)) return;
        const mapped = ALIAS_TO_CANONICAL[raw];
        const canonicalId = mapped ? mapped.id : rawId.trim();
        if (byId.has(canonicalId)) return;
        const group = mapped?.group || explicitGroup || inferProxyGroup(canonicalId);
        byId.set(canonicalId, { id: canonicalId, name: canonicalId, desc: canonicalId, group });
    };

    for (const id of normalizedAgy) {
        add(id);
    }

    if (normalizedAgy.length > 0) {
        // 网关图片后端固定支持该模型，即使 agy 目录未列出也保持可见
        add(IMAGE_MODEL_ID);
    } else {
        for (const id of fallbackModelIds) {
            add(id);
        }
    }

    for (const [key, target] of Object.entries(customMapping || {})) {
        if (key && !key.includes('*') && !key.includes('?')) {
            add(key);
        }
        if (target && !target.startsWith('auto:')) {
            add(target);
        }
    }

    const derivedBares: string[] = [];
    for (const id of byId.keys()) {
        for (const suffix of TIER_SUFFIXES) {
            if (id.endsWith(suffix)) {
                const base = id.slice(0, -suffix.length);
                if (base && isCompliantModel(base, maxFlashMinor) && !byId.has(base)) {
                    derivedBares.push(base);
                }
            }
        }
    }
    for (const base of derivedBares) add(base);

    return Array.from(byId.values()).sort(compareProxyModels);
}
