import { create } from 'zustand';
import { request } from '../utils/request';
import type { AcpStatus } from '../types/config';

interface AcpState {
    /** 首次加载完成前与请求失败时为 null */
    status: AcpStatus | null;
    loading: boolean;
    /** 请求本身失败的原因；agy 自身的错误在 status.error */
    loadError: string | null;
    fetchStatus: () => Promise<void>;
}

let inFlight: Promise<void> | null = null;

/** agy 登录态与模型目录的唯一来源；并发调用共用同一次请求。 */
export const useAcpStore = create<AcpState>((set) => ({
    status: null,
    loading: false,
    loadError: null,
    fetchStatus: () => {
        inFlight ??= (async () => {
            set({ loading: true });
            try {
                const res = await request<AcpStatus | null>('get_acp_status');
                if (!res || typeof res !== 'object') throw new Error('Invalid ACP status response');
                set({
                    status: { ...res, models: Array.isArray(res.models) ? res.models : [] },
                    loadError: null,
                });
            } catch (error) {
                set({ status: null, loadError: error instanceof Error ? error.message : String(error) });
            } finally {
                set({ loading: false });
                inFlight = null;
            }
        })();
        return inFlight;
    },
}));
