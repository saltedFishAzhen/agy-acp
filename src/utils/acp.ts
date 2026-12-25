import type { AcpStatus } from '../types/config';

export type AcpBadgeKind = 'disabled' | 'running' | 'not_logged_in' | 'error';

// 徽标优先级：请求错误 > 未登录 > 后端错误 > 未启用 > 运行中；启用但既未报错也未运行时按出错展示
export function resolveAcpBadgeKind(
    enabled: boolean,
    status: AcpStatus | null,
    loadError: string | null,
): AcpBadgeKind {
    if (loadError) return 'error';
    if (enabled && status?.enabled && status.login_command) return 'not_logged_in';
    if (status && typeof status.error === 'string' && status.error.trim() !== '') return 'error';
    if (!enabled || (status && status.enabled === false)) return 'disabled';
    if (status) {
        if (!status.logged_in) return 'not_logged_in';
        if (status.running) return 'running';
    }
    return 'error';
}
