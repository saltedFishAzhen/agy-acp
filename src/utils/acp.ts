import type { AcpStatus } from '../types/config';

export type AcpBadgeKind = 'running' | 'not_logged_in' | 'error';

// 徽标优先级：请求错误 > 未登录 > 后端错误 > 运行中；既未报错也未运行时按出错展示
export function resolveAcpBadgeKind(
    status: AcpStatus | null,
    loadError: string | null,
): AcpBadgeKind {
    if (loadError || !status) return 'error';
    if (status.login_command) return 'not_logged_in';
    if (status.error?.trim()) return 'error';
    if (!status.logged_in) return 'not_logged_in';
    return status.running ? 'running' : 'error';
}
