import { useState, useEffect, useRef, startTransition } from 'react';
import { Save, Github, User, ExternalLink, RefreshCw, Trash2, LayoutDashboard, KeySquare, Network, Activity, BarChart3, Settings as SettingsIcon, Lock, CheckCircle2, Globe, KeyRound } from 'lucide-react';
import { request as invoke } from '../utils/request';
import { formatBytes } from '../utils/format';
import { open } from '@tauri-apps/plugin-dialog';
import { useConfigStore } from '../stores/useConfigStore';
import { AppConfig } from '../types/config';
import ModalDialog from '../components/common/ModalDialog';
import { showToast } from '../components/common/ToastContainer';
import { cn } from '../utils/cn';
import { useDebugConsole } from '../stores/useDebugConsole';

import { useTranslation } from 'react-i18next';
import { isTauri } from '../utils/env';
import { relaunch } from '@tauri-apps/plugin-process';
import { emit } from '@tauri-apps/api/event';

import DebugConsole from '../components/debug/DebugConsole';
import { motion } from 'framer-motion';
import { ZOOM_LEVELS, getStoredZoom, applyZoom } from '../utils/zoom';
import { rebaseConfigDraft } from '../services/configCoordinator';
import {
    clampUpdateCheckInterval,
    resolveInitialUpdateSettings,
    stripNonAppConfigUpdateFields,
    shouldShowQuietAutostart,
    type UpdateSettingsState,
} from '../utils/settingsUpdateState';

function normalizeDataDirDisplay(path: string): string {
    const trimmed = path.trim();
    if (trimmed.startsWith('\\\\?\\UNC\\')) {
        return `\\\\${trimmed.slice('\\\\?\\UNC\\'.length)}`;
    }
    if (trimmed.startsWith('\\\\?\\')) {
        return trimmed.slice('\\\\?\\'.length);
    }
    if (trimmed.startsWith('//?/UNC/')) {
        return `//${trimmed.slice('//?/UNC/'.length)}`;
    }
    if (trimmed.startsWith('//?/')) {
        return trimmed.slice('//?/'.length);
    }
    return trimmed;
}

type DebugFileUsage = {
    file_count: number;
    total_bytes: number;
    managed_file_count: number;
    managed_bytes: number;
    resolved_dir: string;
};
type DebugCleanupResult = { deleted_files: number; freed_bytes: number };

function DebugUsageRow({ directoryChanged, targetDir }: { directoryChanged: boolean; targetDir: string }) {
    const { t } = useTranslation();
    const [usage, setUsage] = useState<DebugFileUsage | 'error' | null>(null);
    const [revision, setRevision] = useState(0);
    const [clearing, setClearing] = useState(false);
    const [confirmOpen, setConfirmOpen] = useState(false);

    useEffect(() => {
        if (directoryChanged) return;
        let active = true;
        invoke<DebugFileUsage>('get_debug_file_usage').then(
            result => { if (active) setUsage(result); },
            () => { if (active) setUsage('error'); },
        );
        return () => { active = false; };
    }, [directoryChanged, revision]);

    const handleConfirmClear = async () => {
        if (!usage || usage === 'error' || usage.managed_file_count === 0 || clearing) return;
        const confirmedDir = usage.resolved_dir || targetDir;
        setConfirmOpen(false);
        setClearing(true);
        try {
            const res = await invoke<DebugCleanupResult>('clear_debug_files', {
                expectedDir: confirmedDir,
            });
            showToast(
                t('settings.advanced.debug_clear_success', {
                    files: res.deleted_files.toLocaleString(),
                    size: formatBytes(res.freed_bytes),
                }),
                'success'
            );
            setUsage(null);
            setRevision(value => value + 1);
        } catch (error) {
            showToast(`${t('common.error')}: ${error}`, 'error');
            setUsage(null);
            setRevision(value => value + 1);
        } finally {
            setClearing(false);
        }
    };

    const canClear = !directoryChanged && usage !== null && usage !== 'error' && usage.managed_file_count > 0 && !clearing;

    return (
        <>
            <div className="flex flex-wrap items-center justify-between gap-2 px-1 text-sm text-gray-600 dark:text-gray-400">
                <span role="status" className="tabular-nums">
                    {directoryChanged ? t('settings.advanced.debug_usage_save')
                        : usage === 'error' ? t('settings.advanced.debug_usage_unavailable')
                        : usage === null ? t('common.loading')
                        : t('settings.advanced.debug_usage', {
                            files: usage.file_count.toLocaleString(),
                            size: formatBytes(usage.total_bytes),
                        })}
                </span>
                {!directoryChanged && (
                    <div className="flex items-center gap-1">
                        <button
                            type="button"
                            className="btn btn-ghost btn-sm gap-1.5"
                            disabled={usage === null || clearing}
                            onClick={() => {
                                setUsage(null);
                                setRevision(value => value + 1);
                            }}
                        >
                            <RefreshCw size={14} aria-hidden="true" />
                            {t('common.refresh')}
                        </button>
                        <button
                            type="button"
                            className="btn btn-ghost btn-sm gap-1.5 text-red-600 hover:bg-red-50 dark:text-red-400 dark:hover:bg-red-900/20"
                            disabled={!canClear}
                            onClick={() => setConfirmOpen(true)}
                        >
                            <Trash2 size={14} aria-hidden="true" />
                            {t('settings.advanced.debug_clear_btn')}
                        </button>
                    </div>
                )}
            </div>
            <ModalDialog
                isOpen={confirmOpen}
                title={t('settings.advanced.debug_clear_btn')}
                message={
                    usage && usage !== 'error'
                        ? t('settings.advanced.debug_clear_confirm', {
                            managed: usage.managed_file_count.toLocaleString(),
                            managedSize: formatBytes(usage.managed_bytes),
                            files: usage.file_count.toLocaleString(),
                            size: formatBytes(usage.total_bytes),
                            dir: usage.resolved_dir || targetDir,
                        })
                        : ''
                }
                type="confirm"
                isDestructive
                confirmText={t('settings.advanced.debug_clear_btn')}
                cancelText={t('common.cancel')}
                onConfirm={handleConfirmClear}
                onCancel={() => setConfirmOpen(false)}
            />
        </>
    );
}

function Settings() {
    const { t } = useTranslation();
    const { config, loadConfig, saveConfig, updateLanguage, updateTheme, mutateConfig } = useConfigStore();
    const { enable, disable, isEnabled } = useDebugConsole();
    const [activeTab, setActiveTab] = useState<'general' | 'proxy' | 'debug' | 'about'>('general');
    const [appVersion, setAppVersion] = useState<string>('5.0.8');
    const appVersionRef = useRef<string>('5.0.6-beta.7');
    const [updateSettings, setUpdateSettings] = useState<UpdateSettingsState>(() =>
        resolveInitialUpdateSettings({}, '5.0.6-beta.7')
    );
    const [updateIntervalDraft, setUpdateIntervalDraft] = useState<string>('24');
    const [autoLaunchEnabled, setAutoLaunchEnabled] = useState<boolean>(false);
    const [autoLaunchPending, setAutoLaunchPending] = useState<boolean>(false);
    const autoLaunchLoadedRef = useRef<boolean>(false);
    const configBaseRef = useRef<AppConfig | null>(null);
    const [formData, setFormData] = useState<AppConfig>({
        language: 'zh',
        theme: 'system',
        proxy: {
            enabled: false,
            port: 8045,
            api_key: '',
            auto_start: false,
            request_timeout: 120,
            enable_logging: false,
            upstream_proxy: {
                enabled: false,
                url: ''
            },
            debug_logging: {
                enabled: false,
                output_dir: undefined,
                max_storage_mb: 512,
                retention_days: 7,
            },
        },
        cloudflared: {
            enabled: false,
            mode: 'quick',
            port: 7860,
            use_http2: true
        },
        hidden_menu_items: [],
    });

    // Dialog state
    const [dataDirPath, setDataDirPath] = useState<string>('~/.agy_acp/');
    const [pendingDataDir, setPendingDataDir] = useState<string>('');
    const [isMigrateDataDirOpen, setIsMigrateDataDirOpen] = useState(false);
    const [isMigratingDataDir, setIsMigratingDataDir] = useState(false);

    // Update check state
    const [isCheckingUpdate, setIsCheckingUpdate] = useState(false);
    const [updateInfo, setUpdateInfo] = useState<{
        hasUpdate: boolean;
        latestVersion: string;
        currentVersion: string;
        downloadUrl: string;
        source?: string;
        channel?: 'stable' | 'beta';
    } | null>(null);

    // Homebrew Cask state
    const [isBrewInstalled, setIsBrewInstalled] = useState(false);
    const [isBrewUpgrading, setIsBrewUpgrading] = useState(false);
    const [isBrewConfirmOpen, setIsBrewConfirmOpen] = useState(false);
    const [isBrewSuccessOpen, setIsBrewSuccessOpen] = useState(false);
    const [isUpdateConfirmOpen, setIsUpdateConfirmOpen] = useState(false);
    const [preferNativeUpdate, setPreferNativeUpdate] = useState(false);

    // UI Zoom state
    const [uiZoom, setUiZoom] = useState<number>(() => getStoredZoom());

    useEffect(() => {
        const handleZoomChange = (e: Event) => {
            const customEvent = e as CustomEvent<number>;
            if (customEvent.detail) {
                setUiZoom(customEvent.detail);
            }
        };
        window.addEventListener('app-ui-zoom-change', handleZoomChange);
        return () => {
            window.removeEventListener('app-ui-zoom-change', handleZoomChange);
        };
    }, []);

    useEffect(() => {
        loadConfig();

        // 获取真实数据目录路径
        invoke<string>('get_data_dir_path')
            .then(path => setDataDirPath(normalizeDataDirDisplay(path)))
            .catch(err => console.error('Failed to get data dir:', err));

        // 加载更新设置
        invoke<{ auto_check: boolean; last_check_time: number; check_interval_hours: number; update_channel?: 'stable' | 'beta' }>('get_update_settings')
            .then(settings => {
                const resolved = resolveInitialUpdateSettings(settings, appVersionRef.current);
                setUpdateSettings(resolved);
                setUpdateIntervalDraft(String(resolved.check_interval_hours));
            })
            .catch(err => console.error('Failed to load update settings:', err));

        // 获取真实的开机自启状态
        invoke<boolean>('is_auto_launch_enabled')
            .then(enabled => {
                autoLaunchLoadedRef.current = true;
                setAutoLaunchEnabled(enabled);
            })
            .catch(err => console.error('Failed to get auto launch status:', err));

        // 获取应用真实版本号
        if (isTauri()) {
            import('@tauri-apps/api/app').then(({ getVersion }) => {
                getVersion().then(v => {
                    appVersionRef.current = v;
                    setAppVersion(v);
                }).catch(() => {});
            });
        }

        // 检测是否通过 Homebrew Cask 安装 (仅 Tauri 环境)
        if (isTauri()) {
            invoke<boolean>('check_homebrew_installation')
                .then(installed => setIsBrewInstalled(installed))
                .catch(err => console.error('Failed to check Homebrew installation:', err));
        }

    }, [loadConfig]);

    useEffect(() => {
        if (!config) return;
        // React may replay the updater. Capture the previous snapshot once so
        // the initial placeholder values can never become user edits (#4303).
        const previous = configBaseRef.current;
        configBaseRef.current = config;
        setFormData(current => {
            if (!previous) return config;
            const next = rebaseConfigDraft(
                { base: previous, draft: current, conflict: null },
                config
            );
            return next.conflict ? config : next.draft;
        });
        if (!autoLaunchLoadedRef.current && typeof config.auto_launch === 'boolean') {
            setAutoLaunchEnabled(config.auto_launch);
        }
    }, [config]);

    // 删除自动启用调试控制台的逻辑 - 改为用户手动控制

    const handleSave = async () => {
        try {
            // 校验：如果启用了上游代理但没有填写地址，给出提示
            const proxyEnabled = formData.proxy?.upstream_proxy?.enabled;
            const proxyUrl = formData.proxy?.upstream_proxy?.url?.trim();
            if (proxyEnabled && !proxyUrl) {
                showToast(t('proxy.config.upstream_proxy.validation_error'), 'error');
                return;
            }

            await saveConfig(stripNonAppConfigUpdateFields(formData));
            const latestConfig = useConfigStore.getState().config;
            if (latestConfig) {
                configBaseRef.current = latestConfig;
            }
            showToast(t('common.saved'), 'success');

            // 如果修改了代理配置，提示用户需要重启
            if (proxyEnabled && proxyUrl) {
                showToast(t('proxy.config.upstream_proxy.restart_hint'), 'info');
            }
        } catch (error) {
            showToast(`${t('common.error')}: ${error}`, 'error');
        }
    };

    const handleOpenDataDir = async () => {
        try {
            await invoke('open_data_folder');
        } catch (error) {
            showToast(`${t('common.error')}: ${error}`, 'error');
        }
    };

    const handleSelectDataDir = async () => {
        try {
            const selected = await open({
                directory: true,
                multiple: false,
                title: t('settings.advanced.data_dir_select'),
            });
            if (!selected || typeof selected !== 'string') {
                return;
            }
            if (selected === dataDirPath) {
                return;
            }
            setPendingDataDir(selected);
            setIsMigrateDataDirOpen(true);
        } catch (error) {
            showToast(`${t('common.error')}: ${error}`, 'error');
        }
    };

    const confirmMigrateDataDir = async () => {
        if (!pendingDataDir || isMigratingDataDir) {
            return;
        }
        setIsMigratingDataDir(true);
        try {
            const newPath = await invoke<string>('set_data_dir', { path: pendingDataDir });
            setDataDirPath(normalizeDataDirDisplay(newPath));
            setIsMigrateDataDirOpen(false);
            setPendingDataDir('');
            showToast(t('settings.advanced.data_dir_migrated'), 'success');
            showToast(t('settings.advanced.data_dir_restart_hint'), 'info');
        } catch (error) {
            showToast(`${t('common.error')}: ${error}`, 'error');
        } finally {
            setIsMigratingDataDir(false);
        }
    };

    const handleSelectDebugLogDir = async () => {
        try {
            const selected = await open({
                directory: true,
                multiple: false,
                title: t('settings.advanced.debug_log_dir_select'),
            });
            if (selected && typeof selected === 'string') {
                setFormData({
                    ...formData,
                    proxy: {
                        ...formData.proxy,
                        debug_logging: {
                            ...formData.proxy?.debug_logging,
                            enabled: formData.proxy?.debug_logging?.enabled ?? false,
                            output_dir: selected,
                        },
                    },
                });
            }
        } catch (error) {
            showToast(`${t('common.error')}: ${error}`, 'error');
        }
    };

    const handleCheckUpdate = async (explicitChannel?: 'stable' | 'beta') => {
        setIsCheckingUpdate(true);
        setUpdateInfo(null);
        try {
            const result = await invoke<{
                has_update: boolean;
                latest_version: string;
                current_version: string;
                download_url: string;
                source?: string;
                channel?: 'stable' | 'beta';
            }>('check_for_updates', explicitChannel ? { channel: explicitChannel } : undefined);

            setUpdateInfo({
                hasUpdate: result.has_update,
                latestVersion: result.latest_version,
                currentVersion: result.current_version,
                downloadUrl: result.download_url,
                source: result.source,
                channel: result.channel,
            });

            if (result.has_update) {
                const sourceMsg = result.source && result.source !== 'GitHub API' ? ` (via ${result.source})` : '';
                showToast(t('settings.about.new_version_available', { version: result.latest_version }) + sourceMsg, 'info');
                setIsUpdateConfirmOpen(true);
            } else {
                showToast(t('settings.about.latest_version'), 'success');
            }
        } catch (error) {
            showToast(`${t('settings.about.update_check_failed')}: ${error}`, 'error');
        } finally {
            setIsCheckingUpdate(false);
        }
    };

    const handleConfirmUpdate = async () => {
        setIsUpdateConfirmOpen(false);
        // If installed via Homebrew, user didn't choose native update, and updating to a stable release, use Homebrew upgrade.
        // For Beta updates or when user switches to native update, use native auto-updater because Homebrew Cask only tracks stable.
        const shouldUseBrew = isBrewInstalled && !preferNativeUpdate && updateInfo?.channel !== 'beta';
        if (shouldUseBrew) {
            handleBrewUpgrade();
            return;
        }
        if (isTauri()) {
            try {
                await emit('app://trigger-update');
            } catch (err) {
                console.error('Failed to trigger update event:', err);
                if (updateInfo?.downloadUrl) {
                    window.open(updateInfo.downloadUrl, '_blank', 'noopener,noreferrer');
                }
            }
        } else if (updateInfo?.downloadUrl) {
            window.open(updateInfo.downloadUrl, '_blank', 'noopener,noreferrer');
        }
    };

    const handleBrewUpgrade = async () => {
        setIsBrewConfirmOpen(false);
        setIsBrewUpgrading(true);
        try {
            await invoke<string>('brew_upgrade_cask');
            setUpdateInfo(null);
            setIsBrewSuccessOpen(true);
        } catch (error) {
            const errKey = String(error);
            const errMsg = t(`settings.about.brew_error_${errKey}`, t('settings.about.brew_upgrade_failed'));
            showToast(errMsg, 'error');
        } finally {
            setIsBrewUpgrading(false);
        }
    };

    return (
        <motion.div
            initial={{ opacity: 0, y: 10 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.2, ease: "easeOut" }}
            className="h-full w-full overflow-y-auto"
        >
            <div className="p-5 space-y-4 max-w-7xl mx-auto">
                {/* 顶部工具栏：Tab 导航和保存按钮 */}
                <div className="flex flex-wrap justify-between items-center gap-2">
                    {/* Tab 导航 - 采用顶部导航栏样式：外层灰色容器 */}
                    <div className="flex items-center gap-1 bg-gray-100 dark:bg-base-200 rounded-full p-1 w-fit max-w-full overflow-x-auto">
                        <button
                            className={`px-3 sm:px-5 py-2 rounded-full text-sm font-medium transition-all whitespace-nowrap ${activeTab === 'general'
                                ? 'bg-gray-200 dark:bg-gray-700 text-gray-900 dark:text-gray-100 shadow-sm'
                                : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-gray-200'
                                }`}
                            aria-pressed={activeTab === 'general'}
                            onClick={() => startTransition(() => setActiveTab('general'))}
                        >
                            {t('settings.tabs.general')}
                        </button>
                        <button
                            className={`px-3 sm:px-5 py-2 rounded-full text-sm font-medium transition-all whitespace-nowrap ${activeTab === 'proxy'
                                ? 'bg-gray-200 dark:bg-gray-700 text-gray-900 dark:text-gray-100 shadow-sm'
                                : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-gray-200'
                                }`}
                            aria-pressed={activeTab === 'proxy'}
                            onClick={() => startTransition(() => setActiveTab('proxy'))}
                        >
                            {t('settings.tabs.proxy')}
                        </button>
                        <button
                            className={`px-3 sm:px-5 py-2 rounded-full text-sm font-medium transition-all whitespace-nowrap ${activeTab === 'debug'
                                ? 'bg-gray-200 dark:bg-gray-700 text-gray-900 dark:text-gray-100 shadow-sm'
                                : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-gray-200'
                                }`}
                            aria-pressed={activeTab === 'debug'}
                            onClick={() => startTransition(() => setActiveTab('debug'))}
                        >
                            {t('settings.tabs.debug')}
                        </button>
                        <button
                            className={`px-3 sm:px-5 py-2 rounded-full text-sm font-medium transition-all whitespace-nowrap ${activeTab === 'about'
                                ? 'bg-gray-200 dark:bg-gray-700 text-gray-900 dark:text-gray-100 shadow-sm'
                                : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-gray-200'
                                }`}
                            aria-pressed={activeTab === 'about'}
                            onClick={() => startTransition(() => setActiveTab('about'))}
                        >
                            {t('settings.tabs.about')}
                        </button>
                    </div>

                    <button
                        type="button"
                        className="px-4 py-2 bg-blue-600 text-white text-sm font-medium rounded-lg hover:bg-blue-700 transition-colors flex items-center gap-2 shadow-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 focus-visible:ring-offset-2"
                        onClick={handleSave}
                    >
                        <Save className="w-4 h-4" aria-hidden="true" />
                        {t('settings.save')}
                    </button>
                </div>

                {/* 设置表单 */}
                <div className="bg-white dark:bg-base-100 rounded-2xl p-6 shadow-sm border border-gray-100 dark:border-base-200">
                    {/* 通用设置 */}
                    {activeTab === 'general' && (
                        <div className="space-y-6">
                            <h2 className="text-lg font-semibold text-gray-900 dark:text-base-content">{t('settings.general.title')}</h2>

                            {/* 语言选择 */}
                            <div>
                                <label htmlFor="settings-general-language" className="block text-sm font-medium text-gray-900 dark:text-base-content mb-2">{t('settings.general.language')}</label>
                                <select
                                    id="settings-general-language"
                                    className="w-full px-4 py-4 border border-gray-200 dark:border-base-300 rounded-lg focus:outline-none focus:ring-2 focus:ring-blue-500 focus:border-transparent text-gray-900 dark:text-base-content bg-gray-50 dark:bg-base-200"
                                    value={formData.language}
                                    onChange={(e) => {
                                        const newLang = e.target.value;
                                        setFormData({ ...formData, language: newLang });
                                        updateLanguage(newLang);
                                    }}
                                >
                                    <option value="zh">简体中文</option>
                                    <option value="zh-TW">繁體中文</option>
                                    <option value="en">English</option>
                                    <option value="ja">日本語</option>
                                    <option value="tr">Türkçe</option>
                                    <option value="vi">Tiếng Việt</option>
                                    <option value="pt">Português</option>
                                    <option value="ko">한국어</option>
                                    <option value="ru">Русский</option>
                                    <option value="ar">العربية</option>
                                    <option value="es">Español</option>
                                    <option value="my">Bahasa Melayu</option>
                                </select>
                            </div>

                            {/* 主题选择 */}
                            <div>
                                <label htmlFor="settings-general-theme" className="block text-sm font-medium text-gray-900 dark:text-base-content mb-2">{t('settings.general.theme')}</label>
                                <select
                                    id="settings-general-theme"
                                    className="w-full px-4 py-4 border border-gray-200 dark:border-base-300 rounded-lg focus:outline-none focus:ring-2 focus:ring-blue-500 focus:border-transparent text-gray-900 dark:text-base-content bg-gray-50 dark:bg-base-200"
                                    value={formData.theme}
                                    onChange={(e) => {
                                        const newTheme = e.target.value;
                                        setFormData({ ...formData, theme: newTheme });
                                        updateTheme(newTheme);
                                    }}
                                >
                                    <option value="light">{t('settings.general.theme_light')}</option>
                                    <option value="dark">{t('settings.general.theme_dark')}</option>
                                    <option value="system">{t('settings.general.theme_system')}</option>
                                </select>
                            </div>

                            {/* 界面与字体缩放 */}
                            <div>
                                <div className="flex justify-between items-center mb-2">
                                    <label htmlFor="settings-general-ui-zoom" className="block text-sm font-medium text-gray-900 dark:text-base-content">
                                        {t('settings.general.ui_zoom', '界面与字体缩放')}
                                    </label>
                                    <span className="text-xs text-gray-500 dark:text-gray-400">
                                        Cmd / Ctrl + / - / 0
                                    </span>
                                </div>
                                <select
                                    id="settings-general-ui-zoom"
                                    className="w-full px-4 py-4 border border-gray-200 dark:border-base-300 rounded-lg focus:outline-none focus:ring-2 focus:ring-blue-500 focus:border-transparent text-gray-900 dark:text-base-content bg-gray-50 dark:bg-base-200"
                                    value={uiZoom}
                                    onChange={(e) => {
                                        // applyZoom dispatches 'app-ui-zoom-change', which syncs uiZoom
                                        applyZoom(Number(e.target.value));
                                    }}
                                >
                                    {ZOOM_LEVELS.map((level) => (
                                        <option key={level} value={level}>
                                            {level}%{level === 100 ? ` (${t('settings.general.ui_zoom_default', '默认')})` : ''}{level === 120 ? ` (${t('settings.general.ui_zoom_recommended', '推荐大屏')})` : ''}
                                        </option>
                                    ))}
                                </select>
                                <p className="mt-1 text-xs text-gray-500 dark:text-gray-400">
                                    {t('settings.general.ui_zoom_desc', '调整软件整体界面和字体大小，支持随时使用快捷键 Cmd/Ctrl + / - / 0 快速缩放')}
                                </p>
                            </div>

                            {/* 开机自动启动 */}
                            <div className="space-y-3">
                                <div className="flex items-center justify-between gap-4 p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                    <div>
                                        <div className="flex items-center gap-2">
                                            <label
                                                htmlFor="settings-general-auto-launch"
                                                className={cn(
                                                    "font-medium text-gray-900 dark:text-base-content",
                                                    isTauri() && !autoLaunchPending && "cursor-pointer"
                                                )}
                                            >
                                                {t('settings.general.auto_launch')}
                                            </label>
                                            {!isTauri() && (
                                                <span className="text-xs text-orange-500 dark:text-orange-400">
                                                    {t('settings.web_mode_limitation', '(Web 模式不支持)')}
                                                </span>
                                            )}
                                        </div>
                                        <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">{t('settings.general.auto_launch_desc')}</p>
                                    </div>
                                    <label
                                        className={cn(
                                            "relative inline-flex items-center shrink-0",
                                            !isTauri() || autoLaunchPending ? "cursor-not-allowed opacity-60" : "cursor-pointer"
                                        )}
                                    >
                                        <input
                                            id="settings-general-auto-launch"
                                            type="checkbox"
                                            className="sr-only peer"
                                            disabled={!isTauri() || autoLaunchPending}
                                            checked={autoLaunchEnabled}
                                            onChange={async (e) => {
                                                if (!isTauri() || autoLaunchPending) return;
                                                const enabled = e.target.checked;
                                                setAutoLaunchPending(true);
                                                try {
                                                    await mutateConfig(() => invoke('toggle_auto_launch', { enable: enabled }));
                                                    autoLaunchLoadedRef.current = true;
                                                    setAutoLaunchEnabled(enabled);
                                                    showToast(enabled ? t('settings.general.auto_launch_enabled') : t('settings.general.auto_launch_disabled'), 'success');
                                                } catch (error) {
                                                    showToast(`${t('common.error')}: ${error}`, 'error');
                                                } finally {
                                                    setAutoLaunchPending(false);
                                                }
                                            }}
                                        />
                                        <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500"></div>
                                    </label>
                                </div>

                                {shouldShowQuietAutostart(isTauri(), autoLaunchEnabled) && (
                                    <div className="ml-4 pl-3 border-l-2 border-gray-200 dark:border-base-300">
                                        <div className="flex items-center justify-between gap-4 p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                            <div>
                                                <label
                                                    htmlFor="settings-general-quiet-autostart"
                                                    className="font-medium text-gray-900 dark:text-base-content cursor-pointer"
                                                >
                                                    {t('settings.general.quiet_autostart')}
                                                </label>
                                                <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">{t('settings.general.quiet_autostart_desc')}</p>
                                            </div>
                                            <label className="relative inline-flex items-center shrink-0 cursor-pointer">
                                                <input
                                                    id="settings-general-quiet-autostart"
                                                    type="checkbox"
                                                    className="sr-only peer"
                                                    checked={formData.quiet_autostart !== false}
                                                    onChange={async (e) => {
                            const enabled = e.target.checked;
                            const next = { ...formData, quiet_autostart: enabled };
                            setFormData(next);
                            if (!config) {
                                return;
                            }
                            try {
                                await saveConfig(next);
                                showToast(enabled ? t('settings.general.quiet_autostart_enabled') : t('settings.general.quiet_autostart_disabled'), 'success');
                            } catch (error) {
                                showToast(`${t('common.error')}: ${error}`, 'error');
                            }
                                                    }}
                                                />
                                                <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500"></div>
                                            </label>
                                        </div>
                                    </div>
                                )}
                            </div>

                            {/* 自动检查更新 */}
                            <>
                                <div className="flex items-center justify-between p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                    <div>
                                        <div className="font-medium text-gray-900 dark:text-base-content">{t('settings.general.auto_check_update')}</div>
                                        <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">{t('settings.general.auto_check_update_desc')}</p>
                                    </div>
                                    <label className="relative inline-flex items-center cursor-pointer">
                                        <input
                                            type="checkbox"
                                            className="sr-only peer"
                                            checked={updateSettings.auto_check}
                                            onChange={async (e) => {
                                                const enabled = e.target.checked;
                                                const nextInterval = clampUpdateCheckInterval(
                                                    updateIntervalDraft,
                                                    updateSettings.check_interval_hours
                                                );
                                                try {
                                                    await invoke('save_update_settings', {
                            settings: {
                                auto_check: enabled,
                                check_interval_hours: nextInterval
                            }
                                                    });
                                                    setUpdateSettings(prev => ({
                            ...prev,
                            auto_check: enabled,
                            check_interval_hours: nextInterval
                                                    }));
                                                    setUpdateIntervalDraft(String(nextInterval));
                                                    showToast(enabled ? t('settings.general.auto_check_update_enabled') : t('settings.general.auto_check_update_disabled'), 'success');
                                                } catch (error) {
                                                    showToast(`${t('common.error')}: ${error}`, 'error');
                                                }
                                            }}
                                        />
                                        <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500"></div>
                                    </label>
                                </div>

                                {/* 检查间隔 */}
                                {updateSettings.auto_check && (
                                    <div className="ml-4">
                                        <label className="block text-sm font-medium text-gray-900 dark:text-base-content mb-2">{t('settings.general.update_check_interval')}</label>
                                        <input
                                            type="number"
                                            className="w-32 px-4 py-4 border border-gray-200 dark:border-base-300 rounded-lg focus:outline-none focus:ring-2 focus:ring-blue-500 focus:border-transparent text-gray-900 dark:text-base-content bg-gray-50 dark:bg-base-200"
                                            min="1"
                                            max="168"
                                            value={updateIntervalDraft}
                                            onChange={(e) => setUpdateIntervalDraft(e.target.value)}
                                            onBlur={async () => {
                                                const clamped = clampUpdateCheckInterval(
                                                    updateIntervalDraft,
                                                    updateSettings.check_interval_hours
                                                );
                                                setUpdateIntervalDraft(String(clamped));
                                                try {
                                                    await invoke('save_update_settings', {
                            settings: {
                                auto_check: updateSettings.auto_check,
                                check_interval_hours: clamped
                            }
                                                    });
                                                    setUpdateSettings(prev => ({ ...prev, check_interval_hours: clamped }));
                                                    showToast(t('settings.general.update_check_interval_saved'), 'success');
                                                } catch (error) {
                                                    showToast(`${t('common.error')}: ${error}`, 'error');
                                                }
                                            }}
                                        />
                                        <p className="text-sm text-gray-500 dark:text-gray-400 mt-2">{t('settings.general.update_check_interval_desc')}</p>
                                    </div>
                                )}

                                {/* 更新通道选择 */}
                                <div className="flex items-center justify-between p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                    <div>
                                        <div className="font-medium text-gray-900 dark:text-base-content">{t('settings.about.update_channel')}</div>
                                        <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">
                                            {updateSettings.update_channel === 'beta'
                                                ? t('settings.about.channel_beta_hint')
                                                : t('settings.about.channel_stable_desc')}
                                        </p>
                                    </div>
                                    <div className="inline-flex p-1 bg-gray-200/80 dark:bg-base-300 rounded-xl border border-gray-300/60 dark:border-base-100">
                                        <button
                                            type="button"
                                            onClick={async () => {
                                                try {
                                                    await invoke('save_update_settings', {
                            settings: {
                                update_channel: 'stable',
                            }
                                                    });
                                                    setUpdateSettings(prev => ({ ...prev, update_channel: 'stable' }));
                                                    showToast(`${t('settings.about.update_channel')}: ${t('settings.about.channel_stable')}`, 'info');
                                                    handleCheckUpdate('stable');
                                                } catch (err) {
                                                    showToast(`${t('common.error')}: ${err}`, 'error');
                                                }
                                            }}
                                            className={`px-3 py-1.5 rounded-lg text-xs font-semibold transition-all ${
                                                updateSettings.update_channel === 'stable'
                                                    ? 'bg-white dark:bg-base-100 text-blue-600 dark:text-blue-400 shadow-sm'
                                                    : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white'
                                            }`}
                                        >
                                            {t('settings.about.channel_stable')}
                                        </button>
                                        <button
                                            type="button"
                                            onClick={async () => {
                                                try {
                                                    await invoke('save_update_settings', {
                            settings: {
                                update_channel: 'beta',
                            }
                                                    });
                                                    setUpdateSettings(prev => ({ ...prev, update_channel: 'beta' }));
                                                    showToast(`${t('settings.about.update_channel')}: ${t('settings.about.channel_beta')}`, 'info');
                                                    handleCheckUpdate('beta');
                                                } catch (err) {
                                                    showToast(`${t('common.error')}: ${err}`, 'error');
                                                }
                                            }}
                                            className={`px-3 py-1.5 rounded-lg text-xs font-semibold transition-all flex items-center gap-1 ${
                                                updateSettings.update_channel === 'beta'
                                                    ? 'bg-white dark:bg-base-100 text-amber-600 dark:text-amber-400 shadow-sm'
                                                    : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white'
                                            }`}
                                        >
                                            <span>{t('settings.about.channel_beta')}</span>
                                            <span className="w-1.5 h-1.5 rounded-full bg-amber-500 animate-pulse" />
                                        </button>
                                    </div>
                                </div>
                            </>

                            {/* 轻量模式 (释放内存) */}
                            {isTauri() && (
                                <div className="flex items-center justify-between p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                    <div>
                                        <div className="font-medium text-gray-900 dark:text-base-content">{t('settings.general.lightweight_mode')}</div>
                                        <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">{t('settings.general.lightweight_mode_desc')}</p>
                                    </div>
                                    <label className="relative inline-flex items-center cursor-pointer">
                                        <input
                                            type="checkbox"
                                            className="sr-only peer"
                                            checked={formData.lightweight_mode ?? false}
                                            onChange={(e) => {
                                                const enabled = e.target.checked;
                                                setFormData({ ...formData, lightweight_mode: enabled });
                                            }}
                                        />
                                        <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500"></div>
                                    </label>
                                </div>
                            )}

                            {/* 托盘左键单击操作 */}
                            {isTauri() && (
                                <div className="flex items-center justify-between p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                    <div className="pr-4">
                                        <div className="font-medium text-gray-900 dark:text-base-content">
                                            {t('settings.general.tray_click_action')}
                                        </div>
                                        <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">
                                            {t('settings.general.tray_click_action_desc')}
                                        </p>
                                    </div>
                                    <div className="flex items-center bg-gray-200/80 dark:bg-base-300 p-1 rounded-lg shrink-0">
                                        <button
                                            type="button"
                                            onClick={() => setFormData({ ...formData, tray_click_action: 'mini' })}
                                            className={cn(
                                                "px-3 py-1.5 text-xs font-medium rounded-md transition-all cursor-pointer select-none",
                                                (formData.tray_click_action || 'mini') === 'mini'
                                                    ? "bg-white dark:bg-base-100 text-blue-600 dark:text-blue-400 shadow-xs font-semibold"
                                                    : "text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white"
                                            )}
                                        >
                                            {t('settings.general.tray_click_action_mini_short', 'Mini 悬浮窗')}
                                        </button>
                                        <button
                                            type="button"
                                            onClick={() => setFormData({ ...formData, tray_click_action: 'main' })}
                                            className={cn(
                                                "px-3 py-1.5 text-xs font-medium rounded-md transition-all cursor-pointer select-none",
                                                formData.tray_click_action === 'main'
                                                    ? "bg-white dark:bg-base-100 text-blue-600 dark:text-blue-400 shadow-xs font-semibold"
                                                    : "text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white"
                                            )}
                                        >
                                            {t('settings.general.tray_click_action_main_short', '主控制台')}
                                        </button>
                                    </div>
                                </div>
                            )}

                            {/* 数据目录 */}
                            <div>
                                <label className="block text-sm font-medium text-gray-900 dark:text-base-content mb-1">{t('settings.advanced.data_dir')}</label>
                                <div className="flex gap-2">
                                    <input
                                        type="text"
                                        className="flex-1 px-4 py-4 border border-gray-200 dark:border-base-300 rounded-lg bg-gray-50 dark:bg-base-200 text-gray-900 dark:text-base-content font-medium"
                                        value={dataDirPath}
                                        readOnly
                                    />
                                    {isTauri() ? (
                                        <>
                                            <button
                                                className="px-4 py-2 border border-gray-200 dark:border-base-300 text-gray-700 dark:text-gray-300 rounded-lg hover:bg-gray-50 dark:hover:bg-base-200 hover:text-gray-900 dark:hover:text-base-content transition-colors"
                                                onClick={handleSelectDataDir}
                                                disabled={isMigratingDataDir}
                                            >
                                                {t('settings.advanced.select_btn')}
                                            </button>
                                            <button
                                                className="px-4 py-2 border border-gray-200 dark:border-base-300 text-gray-700 dark:text-gray-300 rounded-lg hover:bg-gray-50 dark:hover:bg-base-200 hover:text-gray-900 dark:hover:text-base-content transition-colors"
                                                onClick={handleOpenDataDir}
                                            >
                                                {t('settings.advanced.open_btn')}
                                            </button>
                                        </>
                                    ) : (
                                        <span className="self-center text-xs text-gray-400 dark:text-gray-500 italic px-2">
                                            {t('settings.web_mode_limitation', '(Web 模式不支持)')}
                                        </span>
                                    )}
                                </div>
                                <p className="text-sm text-gray-500 dark:text-gray-400 mt-2">{t('settings.advanced.data_dir_desc')}</p>
                            </div>


                                {/* 菜单显示设置 */}
                                <div className="border-t border-gray-200 dark:border-base-200 pt-6 mt-6">
                                    <h3 className="font-medium text-gray-900 dark:text-base-content mb-3">{t('settings.menu.title')}</h3>
                                    <p className="text-sm text-gray-600 dark:text-gray-400 mb-4">
                                        {t('settings.menu.desc')}
                                    </p>
                                    <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
                                        {[
                                            { path: '/', label: t('nav.dashboard'), icon: LayoutDashboard },
                                            { path: '/api-proxy', label: t('nav.proxy'), icon: Network },
                                            { path: '/apikey-fun', label: t('nav.apikey_fun', '中转站'), icon: KeyRound },
                                            { path: '/monitor', label: t('nav.call_records'), icon: Activity },
                                            { path: '/token-stats', label: t('nav.token_stats'), icon: BarChart3 },
                                            { path: '/user-token', label: t('nav.user_token', 'User Tokens'), icon: KeySquare },
                                            { path: '/security', label: t('nav.security'), icon: Lock },
                                            { path: '/settings', label: t('nav.settings'), icon: SettingsIcon },
                                        ].map((item) => {
                                            const hiddenItems = formData.hidden_menu_items || [];
                                            const isVisible = !hiddenItems.includes(item.path);
                                            const isSettings = item.path === '/settings';

                                            return (
                                                <button
                                                    key={item.path}
                                                    type="button"
                                                    disabled={isSettings}
                                                    aria-pressed={isVisible}
                                                    onClick={async () => {
                            if (!isSettings) {
                                const originalConfig = { ...formData };
                                const hiddenItems = formData.hidden_menu_items || [];
                                const newHiddenItems = isVisible
                                    ? [...hiddenItems, item.path]
                                    : hiddenItems.filter(p => p !== item.path);

                                // 乐观更新 UI
                                const newConfig = {
                                    ...formData,
                                    hidden_menu_items: newHiddenItems
                                };
                                setFormData(newConfig);

                                // 尝试保存
                                try {
                                    await saveConfig(newConfig);
                                } catch (error) {
                                    // 保存失败，回滚到原始快照
                                    setFormData(originalConfig);
                                    showToast(`保存失败，已恢复设置: ${error}`, 'error');
                                }
                            }
                                                    }}
                                                    className={`
                            relative flex flex-col items-center justify-center gap-3 p-4 rounded-xl border-2 transition-all select-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 focus-visible:ring-offset-2
                            ${isSettings
                                ? 'bg-gray-50 dark:bg-base-200 border-gray-100 dark:border-base-300 opacity-60 cursor-not-allowed'
                                : isVisible
                                    ? 'bg-blue-50/50 dark:bg-blue-900/10 border-blue-500 dark:border-blue-500 shadow-sm cursor-pointer'
                                    : 'bg-white dark:bg-base-100 border-gray-200 dark:border-base-300 hover:border-gray-300 dark:hover:border-base-content/20 text-gray-600 dark:text-gray-300 cursor-pointer'
                            }
                                                    `}
                                                >
                                                    {/* 选中标记 */}
                                                    {isVisible && (
                            <div className="absolute top-2 end-2 text-blue-500" aria-hidden="true">
                                <CheckCircle2 size={16} fill="currentColor" className="text-white dark:text-base-100" />
                            </div>
                                                    )}

                                                    {isSettings && (
                            <div className="absolute top-2 end-2 text-xs font-bold text-gray-500 dark:text-gray-400 bg-gray-200 dark:bg-base-300 px-1.5 py-0.5 rounded">
                                {t('settings.menu.required')}
                            </div>
                                                    )}

                                                    <div className={`
                            p-3 rounded-xl transition-colors
                            ${isVisible
                                ? 'bg-blue-100 dark:bg-blue-900/30 text-blue-600 dark:text-blue-400'
                                : 'bg-gray-100 dark:bg-base-200 text-gray-500 dark:text-base-content/60'
                            }
                                                    `}>
                            <item.icon size={24} aria-hidden="true" />
                                                    </div>

                                                    <span className={`font-medium text-sm ${isVisible ? 'text-blue-900 dark:text-blue-100' : 'text-gray-600 dark:text-gray-300'}`}>
                            {item.label}
                                                    </span>
                                                </button>
                                            );
                                        })}
                                    </div>
                                    <p className="text-xs text-gray-500 dark:text-gray-400 mt-4 flex items-center gap-1.5">
                                        <span className="w-1.5 h-1.5 rounded-full bg-gray-400 inline-block shrink-0"></span>
                                        {t('settings.menu.selected_items_note')}
                                    </p>
                                </div>
                        </div>
                    )}

                    {/* 调试设置 */}
                    {activeTab === 'debug' && (
                        <div className="space-y-6 animate-in fade-in duration-500">
                            {/* 调试控制台（纯内存实时日志） */}
                            <div className="space-y-3">
                                <div className="flex items-center justify-between p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                    <div>
                                        <div className="font-medium text-gray-900 dark:text-base-content">
                                            {t('settings.debug.title')}
                                        </div>
                                        <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">
                                            {t('settings.debug.desc')}
                                        </p>
                                    </div>
                                    <label className="relative inline-flex items-center cursor-pointer">
                                        <input
                                            type="checkbox"
                                            className="sr-only peer"
                                            checked={isEnabled}
                                            onChange={(e) => e.target.checked ? enable() : disable()}
                                        />
                                        <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500"></div>
                                        <span className="ml-3 text-sm font-medium text-gray-700 dark:text-gray-300">
                                            {isEnabled ? t('settings.debug.enabled') : t('settings.debug.disabled')}
                                        </span>
                                    </label>
                                </div>

                                {isEnabled && (
                                    <div className="h-[calc(100vh-420px)] min-h-[360px]">
                                        <DebugConsole embedded />
                                    </div>
                                )}
                            </div>

                            {/* 调试日志（完整请求/响应报文落盘） */}
                            <div className="border-t border-gray-200 dark:border-base-200 pt-5">
                                <div className="space-y-3">
                                    <div className="flex items-center justify-between p-4 bg-gray-50 dark:bg-base-200 rounded-lg border border-gray-100 dark:border-base-300">
                                        <div>
                                            <div className="font-medium text-gray-900 dark:text-base-content">
                                                {t('settings.advanced.debug_logs_title')}
                                            </div>
                                            <p className="text-sm text-gray-600 dark:text-gray-400 mt-1">
                                                {t('settings.advanced.debug_logs_enable_desc')}
                                            </p>
                                        </div>
                                        <label className="relative inline-flex items-center cursor-pointer">
                                            <input
                                                type="checkbox"
                                                className="sr-only peer"
                                                checked={formData.proxy?.debug_logging?.enabled ?? false}
                                                onChange={(e: React.ChangeEvent<HTMLInputElement>) => setFormData({
                                                    ...formData,
                                                    proxy: {
                            ...formData.proxy,
                            debug_logging: {
                                ...formData.proxy?.debug_logging,
                                enabled: e.target.checked,
                            },
                                                    },
                                                })}
                                            />
                                            <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500"></div>
                                        </label>
                                    </div>
                                    {config && (
                                        <DebugUsageRow
                                            key={config.config_revision}
                                            directoryChanged={(formData.proxy?.debug_logging?.output_dir ?? '') !== (config.proxy?.debug_logging?.output_dir ?? '')}
                                            targetDir={config.proxy?.debug_logging?.output_dir || `${dataDirPath.replace(/\/$/, '')}/debug_logs`}
                                        />
                                    )}
                                    {(formData.proxy?.debug_logging?.enabled ?? false) && (
                                        <>
                                            <div className="bg-amber-50 dark:bg-amber-900/20 border border-amber-200 dark:border-amber-700/30 rounded-lg p-3">
                                                <p className="text-sm text-amber-700 dark:text-amber-400">
                                                    {t('settings.advanced.debug_logs_desc')}
                                                </p>
                                            </div>
                                            <div>
                                                <label className="block text-sm font-medium text-gray-900 dark:text-base-content mb-1">
                                                    {t('settings.advanced.debug_log_dir')}
                                                </label>
                                                <div className="flex gap-2">
                                                    <input
                            type="text"
                            className="flex-1 px-4 py-3 border border-gray-200 dark:border-base-300 rounded-lg bg-gray-50 dark:bg-base-200 text-gray-900 dark:text-base-content font-medium"
                            value={formData.proxy?.debug_logging?.output_dir || ''}
                            placeholder={`${dataDirPath.replace(/\/$/, '')}/debug_logs`}
                            onChange={(e: React.ChangeEvent<HTMLInputElement>) => setFormData({
                                ...formData,
                                proxy: {
                                    ...formData.proxy,
                                    debug_logging: {
                                        ...formData.proxy?.debug_logging,
                                        enabled: formData.proxy?.debug_logging?.enabled ?? false,
                                        output_dir: e.target.value || undefined,
                                    },
                                },
                            })}
                                                    />
                                                    {isTauri() && (
                            <button
                                className="px-4 py-2 border border-gray-200 dark:border-base-300 text-gray-700 dark:text-gray-300 rounded-lg hover:bg-gray-50 dark:hover:bg-base-200 transition-colors"
                                onClick={handleSelectDebugLogDir}
                            >
                                {t('settings.advanced.select_btn')}
                            </button>
                                                    )}
                                                </div>
                                                <p className="text-xs text-gray-500 dark:text-gray-400 mt-2">
                                                    {t('settings.advanced.debug_log_dir_hint', { path: dataDirPath.replace(/\/$/, '') })}
                                                </p>
                                            </div>
                                            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 pt-1">
                                                <div>
                                                    <label className="block text-sm font-medium text-gray-900 dark:text-base-content mb-1">
                            {t('settings.advanced.debug_max_storage_mb')}
                                                    </label>
                                                    <input
                            type="number"
                            min={0}
                            max={102400}
                            className="w-full px-4 py-2.5 border border-gray-200 dark:border-base-300 rounded-lg bg-gray-50 dark:bg-base-200 text-gray-900 dark:text-base-content font-medium"
                            value={formData.proxy?.debug_logging?.max_storage_mb ?? 512}
                            onChange={(e: React.ChangeEvent<HTMLInputElement>) => {
                                const parsed = Math.max(0, parseInt(e.target.value, 10) || 0);
                                setFormData({
                                    ...formData,
                                    proxy: {
                                        ...formData.proxy,
                                        debug_logging: {
                                            ...formData.proxy?.debug_logging,
                                            enabled: formData.proxy?.debug_logging?.enabled ?? false,
                                            max_storage_mb: parsed,
                                        },
                                    },
                                });
                            }}
                                                    />
                                                    <p className="text-xs text-gray-500 dark:text-gray-400 mt-1.5">
                            {t('settings.advanced.debug_max_storage_mb_hint')}
                                                    </p>
                                                </div>
                                                <div>
                                                    <label className="block text-sm font-medium text-gray-900 dark:text-base-content mb-1">
                            {t('settings.advanced.debug_retention_days')}
                                                    </label>
                                                    <input
                            type="number"
                            min={0}
                            max={3650}
                            className="w-full px-4 py-2.5 border border-gray-200 dark:border-base-300 rounded-lg bg-gray-50 dark:bg-base-200 text-gray-900 dark:text-base-content font-medium"
                            value={formData.proxy?.debug_logging?.retention_days ?? 7}
                            onChange={(e: React.ChangeEvent<HTMLInputElement>) => {
                                const parsed = Math.max(0, parseInt(e.target.value, 10) || 0);
                                setFormData({
                                    ...formData,
                                    proxy: {
                                        ...formData.proxy,
                                        debug_logging: {
                                            ...formData.proxy?.debug_logging,
                                            enabled: formData.proxy?.debug_logging?.enabled ?? false,
                                            retention_days: parsed,
                                        },
                                    },
                                });
                            }}
                                                    />
                                                    <p className="text-xs text-gray-500 dark:text-gray-400 mt-1.5">
                            {t('settings.advanced.debug_retention_days_hint')}
                                                    </p>
                                                </div>
                                            </div>
                                        </>
                                    )}
                                </div>
                            </div>
                        </div>
                    )}

                    {/* 代理设置 */}
                    {activeTab === 'proxy' && (
                        <div className="space-y-4 animate-in fade-in duration-300">
                            {/* [FIX #1701] 恢复全局上游代理设置 */}
                            <div className="group bg-white dark:bg-base-100 rounded-xl p-5 border border-gray-100 dark:border-base-200 hover:border-blue-200 transition-all duration-300 shadow-sm relative overflow-hidden">
                                <div className="absolute top-0 right-0 w-24 h-24 bg-blue-500/5 -mr-12 -mt-12 rounded-full blur-2xl group-hover:bg-blue-500/10 transition-colors"></div>
                                <div className="flex items-center justify-between mb-5 relative z-10">
                                    <div className="flex items-center gap-4">
                                        <div className="w-10 h-10 rounded-xl bg-blue-50 dark:bg-blue-900/20 flex items-center justify-center text-blue-500 group-hover:bg-blue-500 group-hover:text-white transition-all duration-300 shadow-sm">
                                            <Globe size={18} />
                                        </div>
                                        <div>
                                            <div className="font-bold text-gray-900 dark:text-gray-100 text-sm">{t('proxy.config.upstream_proxy.title')}</div>
                                            <p className="text-[11px] text-gray-500 dark:text-gray-400 mt-0.5 leading-tight max-w-md">
                                                {t('proxy.config.upstream_proxy.desc_short')}
                                            </p>
                                        </div>
                                    </div>
                                    <label className="relative inline-flex items-center cursor-pointer scale-90">
                                        <input
                                            type="checkbox"
                                            className="sr-only peer"
                                            checked={formData.proxy?.upstream_proxy?.enabled ?? false}
                                            onChange={(e) => setFormData({
                                                ...formData,
                                                proxy: {
                                                    ...formData.proxy,
                                                    upstream_proxy: {
                            ...formData.proxy?.upstream_proxy,
                            enabled: e.target.checked
                                                    }
                                                }
                                            })}
                                        />
                                        <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500 shadow-inner"></div>
                                    </label>
                                </div>

                                {formData.proxy?.upstream_proxy?.enabled && (
                                    <div className="space-y-4 animate-in slide-in-from-top-2 duration-300 relative z-10">
                                        <div className="pt-4 border-t border-gray-50 dark:border-base-300">
                                            <label className="block text-[10px] font-bold text-gray-400 dark:text-gray-500 uppercase tracking-widest mb-2.5">
                                                {t('proxy.config.upstream_proxy.url')}
                                            </label>
                                            <div className="relative group/input">
                                                <input
                                                    type="text"
                                                    className="w-full px-4 py-2.5 bg-gray-50 dark:bg-base-200 border border-gray-100 dark:border-base-300 rounded-xl focus:ring-2 focus:ring-blue-500/20 focus:border-blue-500 outline-none text-sm font-medium transition-all shadow-inner"
                                                    placeholder={t('proxy.config.upstream_proxy.url_placeholder')}
                                                    value={formData.proxy?.upstream_proxy?.url || ''}
                                                    onChange={(e) => setFormData({
                            ...formData,
                            proxy: {
                                ...formData.proxy,
                                upstream_proxy: {
                                    ...formData.proxy?.upstream_proxy,
                                    url: e.target.value
                                }
                            }
                                                    })}
                                                />
                                            </div>
                                            <div className="mt-4 bg-amber-50/40 dark:bg-amber-900/10 rounded-xl p-3.5 border border-amber-100/50 dark:border-amber-800/20 text-[11px] text-amber-700 dark:text-amber-400 flex items-start gap-3 transition-colors hover:bg-amber-50/60">
                                                <div className="mt-0.5 p-1 bg-amber-100/80 dark:bg-amber-800/40 rounded-lg shadow-sm">
                                                    <Network size={12} className="text-amber-600 dark:text-amber-400" />
                                                </div>
                                                <div className="leading-relaxed">
                                                    <span className="font-bold mr-1.5 opacity-80 uppercase tracking-tighter">Tip:</span>
                                                    {t('proxy.config.upstream_proxy.socks5h_hint')}
                                                </div>
                                            </div>
                                        </div>
                                    </div>
                                )}

                                <div className="mt-4 pt-4 border-t border-gray-50 dark:border-base-300 flex items-center justify-between relative z-10">
                                    <div>
                                        <div className="font-medium text-gray-800 dark:text-gray-200 text-xs">
                                            {t('proxy.config.upstream_proxy.use_system_proxy')}
                                        </div>
                                        <p className="text-[11px] text-gray-500 dark:text-gray-400 mt-0.5 leading-tight max-w-[320px]">
                                            {t('proxy.config.upstream_proxy.use_system_proxy_desc')}
                                        </p>
                                    </div>
                                    <label className="relative inline-flex items-center cursor-pointer scale-90">
                                        <input
                                            type="checkbox"
                                            className="sr-only peer"
                                            checked={formData.proxy?.upstream_proxy?.use_system_proxy ?? true}
                                            onChange={(e) => setFormData({
                                                ...formData,
                                                proxy: {
                                                    ...formData.proxy,
                                                    upstream_proxy: {
                            ...formData.proxy?.upstream_proxy,
                            use_system_proxy: e.target.checked
                                                    }
                                                }
                                            })}
                                        />
                                        <div className="w-11 h-6 bg-gray-200 dark:bg-base-300 peer-focus:outline-none peer-focus-visible:ring-2 peer-focus-visible:ring-blue-500 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-offset-base-100 rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-5 after:w-5 after:transition-all peer-checked:bg-blue-500 shadow-inner"></div>
                                    </label>
                                </div>
                            </div>
                        </div>
                    )}

                    {activeTab === 'about' && (
                        <div className="flex flex-col h-full animate-in fade-in duration-500">
                            <div className="flex-1 flex flex-col justify-center items-center space-y-8">
                                {/* Branding Section */}
                                <div className="text-center space-y-4">
                                    <div className="relative inline-block group">
                                        <div className="absolute inset-0 bg-blue-500/20 rounded-3xl blur-xl group-hover:blur-2xl transition-all duration-500"></div>
                                        <img
                                            src="/icon.png"
                                            alt="Agy ACP Logo"
                                            className="relative w-24 h-24 rounded-3xl shadow-2xl transform group-hover:scale-105 transition-all duration-500 rotate-3 group-hover:rotate-6 object-cover bg-white dark:bg-black"
                                        />
                                    </div>

                                    <div>
                                        <h3 className="text-3xl font-black text-gray-900 dark:text-base-content tracking-tight mb-2">{t('common.app_name', 'Agy ACP')}</h3>
                                        <div className="flex items-center justify-center gap-2 text-sm">
                                            v{appVersion}
                                            <span className="text-gray-400 dark:text-gray-600">•</span>
                                            <span className="text-gray-500 dark:text-gray-400">{t('settings.branding.subtitle')}</span>
                                        </div>
                                    </div>
                                </div>

                                {/* Cards Grid */}
                                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 w-full max-w-xl px-4">
                                    {/* Original author: attribution required by CC BY-NC-SA 4.0 */}
                                    <a
                                        href="https://github.com/lbjlaq/Antigravity-Manager"
                                        target="_blank"
                                        rel="noreferrer"
                                        className="bg-white dark:bg-base-100 p-4 rounded-2xl border border-gray-100 dark:border-base-300 shadow-sm hover:shadow-md hover:border-blue-200 dark:hover:border-blue-800 transition-all group flex flex-col items-center text-center gap-3 cursor-pointer"
                                    >
                                        <div className="p-3 bg-blue-50 dark:bg-blue-900/20 rounded-xl group-hover:scale-110 transition-transform duration-300">
                                            <User className="w-6 h-6 text-blue-500" />
                                        </div>
                                        <div>
                                            <div className="text-xs text-gray-400 uppercase tracking-wider font-semibold mb-1">{t('settings.about.author')}</div>
                                            <div className="font-bold text-gray-900 dark:text-base-content">Ctrler</div>
                                        </div>
                                    </a>

                                    {/* GitHub Card */}
                                    <a
                                        href="https://github.com/saltedFishAzhen/agy-acp"
                                        target="_blank"
                                        rel="noreferrer"
                                        className="bg-white dark:bg-base-100 p-4 rounded-2xl border border-gray-100 dark:border-base-300 shadow-sm hover:shadow-md hover:border-gray-300 dark:hover:border-gray-600 transition-all group flex flex-col items-center text-center gap-3 cursor-pointer"
                                    >
                                        <div className="p-3 bg-gray-50 dark:bg-gray-800 rounded-xl group-hover:scale-110 transition-transform duration-300">
                                            <Github className="w-6 h-6 text-gray-900 dark:text-white" />
                                        </div>
                                        <div>
                                            <div className="text-xs text-gray-400 uppercase tracking-wider font-semibold mb-1">{t('settings.about.github')}</div>
                                            <div className="flex items-center gap-1 font-bold text-gray-900 dark:text-base-content">
                                                <span>{t('settings.about.view_code')}</span>
                                                <ExternalLink className="w-3 h-3 text-gray-400" />
                                            </div>
                                        </div>
                                    </a>
                                </div>

                                {/* Tech Stack Badges */}
                                <div className="flex gap-2 justify-center">
                                    <div className="px-3 py-1 bg-gray-50 dark:bg-base-200 rounded-lg text-xs font-medium text-gray-500 dark:text-gray-400 border border-gray-100 dark:border-base-300">
                                        Tauri v2
                                    </div>
                                    <div className="px-3 py-1 bg-gray-50 dark:bg-base-200 rounded-lg text-xs font-medium text-gray-500 dark:text-gray-400 border border-gray-100 dark:border-base-300">
                                        React 19
                                    </div>
                                    <div className="px-3 py-1 bg-gray-50 dark:bg-base-200 rounded-lg text-xs font-medium text-gray-500 dark:text-gray-400 border border-gray-100 dark:border-base-300">
                                        TypeScript
                                    </div>
                                </div>

                                {/* Update Channel Selector */}
                                <div className="flex flex-col items-center gap-2">
                                    <div className="flex items-center gap-2 text-xs font-medium text-gray-500 dark:text-gray-400">
                                        <span>{t('settings.about.update_channel')}:</span>
                                        <div className="inline-flex p-1 bg-gray-100 dark:bg-base-300 rounded-xl border border-gray-200/60 dark:border-base-200">
                                            <button
                                                type="button"
                                                onClick={async () => {
                                                    try {
                            await invoke('save_update_settings', {
                                settings: {
                                    update_channel: 'stable',
                                }
                            });
                            setUpdateSettings(prev => ({ ...prev, update_channel: 'stable' }));
                            setUpdateInfo(null);
                            showToast(`${t('settings.about.update_channel')}: ${t('settings.about.channel_stable')}`, 'info');
                                                    } catch (err) {
                            showToast(`${t('common.error')}: ${err}`, 'error');
                                                    }
                                                }}
                                                className={`px-3 py-1 rounded-lg text-xs font-semibold transition-all ${
                                                    updateSettings.update_channel === 'stable'
                            ? 'bg-white dark:bg-base-100 text-blue-600 dark:text-blue-400 shadow-sm'
                            : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white'
                                                }`}
                                            >
                                                {t('settings.about.channel_stable')}
                                            </button>
                                            <button
                                                type="button"
                                                onClick={async () => {
                                                    try {
                            await invoke('save_update_settings', {
                                settings: {
                                    update_channel: 'beta',
                                }
                            });
                            setUpdateSettings(prev => ({ ...prev, update_channel: 'beta' }));
                            showToast(`${t('settings.about.update_channel')}: ${t('settings.about.channel_beta')}`, 'info');
                            handleCheckUpdate('beta');
                                                    } catch (err) {
                            showToast(`${t('common.error')}: ${err}`, 'error');
                                                    }
                                                }}
                                                className={`px-3 py-1 rounded-lg text-xs font-semibold transition-all flex items-center gap-1 ${
                                                    updateSettings.update_channel === 'beta'
                            ? 'bg-white dark:bg-base-100 text-amber-600 dark:text-amber-400 shadow-sm'
                            : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white'
                                                }`}
                                            >
                                                <span>{t('settings.about.channel_beta')}</span>
                                                <span className="w-1.5 h-1.5 rounded-full bg-amber-500 animate-pulse" />
                                            </button>
                                        </div>
                                    </div>
                                    {updateSettings.update_channel === 'beta' && (
                                        <p className="text-[11px] text-amber-600/90 dark:text-amber-400/90">
                                            {t('settings.about.channel_beta_hint')}
                                        </p>
                                    )}
                                </div>

                                {/* Check for Updates */}
                                <div className="flex flex-col items-center gap-3">
                                    <button
                                        onClick={() => handleCheckUpdate()}
                                        disabled={isCheckingUpdate}
                                        className="px-6 py-2.5 bg-blue-600 hover:bg-blue-700 disabled:bg-gray-300 dark:disabled:bg-gray-700 text-white font-medium rounded-lg transition-all flex items-center gap-2 shadow-sm hover:shadow-md disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 focus-visible:ring-offset-2"
                                    >
                                        <RefreshCw className={`w-4 h-4 ${isCheckingUpdate ? 'animate-spin' : ''}`} />
                                        {isCheckingUpdate ? t('settings.about.checking_update') : t('settings.about.check_update')}
                                    </button>

                                    {/* Update Status */}
                                    {updateInfo && !isCheckingUpdate && (
                                        <div className="text-center">
                                            {updateInfo.hasUpdate ? (
                                                <div className="flex flex-col items-center gap-2">
                                                    <div className="flex items-center gap-1.5 text-sm text-orange-600 dark:text-orange-400 font-medium">
                            <span>{t('settings.about.new_version_available', { version: updateInfo.latestVersion })}</span>
                            {updateInfo.channel === 'beta' && (
                                <span className="px-1.5 py-0.2 text-[10px] font-semibold rounded bg-amber-100 dark:bg-amber-900/40 text-amber-700 dark:text-amber-300 border border-amber-200 dark:border-amber-800">
                                    Beta
                                </span>
                            )}
                                                    </div>
                                                    <div className="flex items-center gap-2 flex-wrap justify-center">
                            {isBrewInstalled && !preferNativeUpdate && updateInfo.channel !== 'beta' ? (
                                <button
                                    onClick={() => setIsBrewConfirmOpen(true)}
                                    disabled={isBrewUpgrading}
                                    className="px-4 py-1.5 bg-green-500 hover:bg-green-600 disabled:bg-gray-300 dark:disabled:bg-gray-700 text-white text-sm rounded-lg transition-colors flex items-center gap-1.5 disabled:cursor-not-allowed"
                                >
                                    {isBrewUpgrading ? (
                                        <>
                                            <RefreshCw className="w-3.5 h-3.5 animate-spin" />
                                            {t('settings.about.brew_upgrading')}
                                        </>
                                    ) : (
                                        t('settings.about.brew_upgrade')
                                    )}
                                </button>
                            ) : (
                                isTauri() && (
                                    <button
                                        onClick={handleConfirmUpdate}
                                        className="px-4 py-1.5 bg-blue-600 hover:bg-blue-700 text-white text-sm rounded-lg transition-all shadow-sm active:scale-95 flex items-center gap-1.5"
                                    >
                                        <RefreshCw className="w-3.5 h-3.5" />
                                        {t('settings.about.upgrade_now_btn', { defaultValue: '立即自动更新' })}
                                    </button>
                                )
                            )}
                            <a
                                href={updateInfo.downloadUrl}
                                target="_blank"
                                rel="noreferrer"
                                className="px-4 py-1.5 bg-gray-100 hover:bg-gray-200 dark:bg-base-200 dark:hover:bg-base-300 text-gray-700 dark:text-gray-200 text-sm rounded-lg transition-colors flex items-center gap-1.5 border border-gray-200 dark:border-base-300"
                            >
                                {t('settings.about.download_update')}
                                <ExternalLink className="w-3.5 h-3.5" />
                            </a>
                                                    </div>
                                                    {isBrewInstalled && updateInfo.channel !== 'beta' && (
                            <div className="flex items-center justify-center">
                                <button
                                    type="button"
                                    onClick={() => setPreferNativeUpdate(!preferNativeUpdate)}
                                    className="text-[11px] text-blue-600 dark:text-blue-400 hover:underline cursor-pointer"
                                >
                                    {preferNativeUpdate ? t('settings.about.brew_switch_to_brew') : t('settings.about.brew_switch_to_native')}
                                </button>
                            </div>
                                                    )}
                                                    {isBrewInstalled && updateInfo.channel === 'beta' && (
                            <p className="text-[11px] text-amber-600/90 dark:text-amber-400/90 max-w-md text-center">
                                {t('settings.about.brew_beta_notice', {
                                    defaultValue: 'Homebrew 仅支持稳定版更新，检测到测试版更新，已为您切换为原生自动更新。'
                                })}
                            </p>
                                                    )}
                                                </div>
                                            ) : (
                                                <div className="text-sm text-green-600 dark:text-green-400 font-medium">
                                                    ✓ {t('settings.about.latest_version')}
                                                </div>
                                            )}
                                        </div>
                                    )}
                                </div>
                            </div>

                            <div className="text-center text-[10px] text-gray-300 dark:text-gray-600 mt-auto pb-2">
                                {t('settings.about.copyright')}
                            </div>
                        </div>
                    )
                    }
                </div >



                <ModalDialog
                    isOpen={isMigrateDataDirOpen}
                    title={t('settings.advanced.data_dir_migrate_title')}
                    type="confirm"
                    confirmText={isMigratingDataDir ? t('common.loading') : t('common.confirm')}
                    cancelText={t('common.cancel')}
                    onConfirm={confirmMigrateDataDir}
                    onCancel={() => {
                        if (!isMigratingDataDir) {
                            setIsMigrateDataDirOpen(false);
                            setPendingDataDir('');
                        }
                    }}
                >
                    <p className="text-sm text-gray-600 dark:text-gray-400 whitespace-pre-line">
                        {t('settings.advanced.data_dir_migrate_msg', { path: pendingDataDir })}
                    </p>
                </ModalDialog>

                {/* Homebrew Upgrade Confirm Modal */}
                <ModalDialog
                    isOpen={isBrewConfirmOpen}
                    title={t('settings.about.brew_confirm_title')}
                    type="confirm"
                    confirmText={t('settings.about.brew_confirm_btn')}
                    cancelText={t('common.cancel')}
                    onConfirm={handleBrewUpgrade}
                    onCancel={() => setIsBrewConfirmOpen(false)}
                >
                    <div className="space-y-3">
                        <p className="text-sm text-gray-600 dark:text-gray-400">
                            {t('settings.about.brew_confirm_desc')}
                        </p>
                        <div className="bg-gray-50 dark:bg-base-200 rounded-lg p-3">
                            <div className="flex items-center justify-between gap-2">
                                <code className="text-xs text-gray-700 dark:text-gray-300 break-all">brew upgrade --cask agy-acp</code>
                                <button
                                    className="shrink-0 px-2 py-1 text-xs text-gray-500 hover:text-gray-700 dark:text-gray-400 dark:hover:text-gray-200 border border-gray-200 dark:border-base-300 rounded hover:bg-gray-100 dark:hover:bg-base-300 transition-colors"
                                    onClick={() => {
                                        navigator.clipboard.writeText('brew upgrade --cask agy-acp');
                                        showToast(t('common.copied', 'Copied'), 'success');
                                    }}
                                >
                                    {t('common.copy', 'Copy')}
                                </button>
                            </div>
                        </div>
                        <div className="bg-amber-50 dark:bg-amber-900/20 border border-amber-200 dark:border-amber-700/30 rounded-lg p-3">
                            <p className="text-xs text-amber-700 dark:text-amber-400 mb-2">{t('settings.about.brew_quarantine_hint')}</p>
                            <div className="flex items-center justify-between gap-2">
                                <code className="text-xs text-amber-800 dark:text-amber-300 break-all">sudo xattr -rd com.apple.quarantine "/Applications/Agy ACP.app"</code>
                                <button
                                    className="shrink-0 px-2 py-1 text-xs text-amber-600 hover:text-amber-800 dark:text-amber-400 dark:hover:text-amber-200 border border-amber-200 dark:border-amber-700 rounded hover:bg-amber-100 dark:hover:bg-amber-900/30 transition-colors"
                                    onClick={() => {
                                        navigator.clipboard.writeText('sudo xattr -rd com.apple.quarantine "/Applications/Agy ACP.app"');
                                        showToast(t('common.copied', 'Copied'), 'success');
                                    }}
                                >
                                    {t('common.copy', 'Copy')}
                                </button>
                            </div>
                        </div>
                    </div>
                </ModalDialog>

                {/* Homebrew Upgrade Success Modal */}
                <ModalDialog
                    isOpen={isBrewSuccessOpen}
                    title={t('settings.about.brew_success_title')}
                    type="success"
                    confirmText={t('settings.about.brew_restart_btn')}
                    onConfirm={async () => {
                        try {
                            await relaunch();
                        } catch {
                            setIsBrewSuccessOpen(false);
                            showToast(t('settings.about.brew_restart_failed'), 'error');
                        }
                    }}
                >
                    <p className="text-sm text-gray-600 dark:text-gray-400">
                        {t('settings.about.brew_upgrade_success')}
                    </p>
                </ModalDialog>

                {/* 新版本自动更新确认弹窗 */}
                <ModalDialog
                    isOpen={isUpdateConfirmOpen}
                    title={t('settings.about.update_dialog_title', { defaultValue: '发现新版本可用' })}
                    type="confirm"
                    confirmText={t('settings.about.upgrade_now_btn', { defaultValue: '立即下载并自动更新' })}
                    cancelText={t('common.cancel', { defaultValue: '稍后再说' })}
                    onConfirm={handleConfirmUpdate}
                    onCancel={() => setIsUpdateConfirmOpen(false)}
                >
                    <div className="space-y-3 py-1 text-sm text-gray-700 dark:text-gray-300">
                        <p className="text-xs text-gray-600 dark:text-gray-400 leading-relaxed">
                            {t('settings.about.update_confirm_desc', {
                                defaultValue: '检测到最新版本，点击“立即下载并自动更新”将直接启动自动下载并在准备就绪后覆盖安装生效。',
                            })}
                        </p>
                        <div className="bg-gray-50 dark:bg-base-200 p-3 rounded-lg border border-gray-200 dark:border-base-300 space-y-1.5 font-mono text-xs">
                            <div className="flex items-center justify-between">
                                <span className="text-gray-500">{t('settings.about.current_version')}:</span>
                                <span className="font-semibold text-gray-800 dark:text-gray-200">{updateInfo?.currentVersion || appVersion}</span>
                            </div>
                            <div className="flex items-center justify-between">
                                <span className="text-gray-500">{t('settings.about.latest_version_label', { defaultValue: '最新版本' })}:</span>
                                <div className="flex items-center gap-1.5">
                                    <span className="font-bold text-emerald-600 dark:text-emerald-400">{updateInfo?.latestVersion}</span>
                                    {updateInfo?.channel === 'beta' && (
                                        <span className="px-1.5 py-0.2 text-[10px] font-semibold rounded bg-amber-100 dark:bg-amber-900/40 text-amber-700 dark:text-amber-300 border border-amber-200 dark:border-amber-800">
                                            Beta
                                        </span>
                                    )}
                                </div>
                            </div>
                            {updateInfo?.source && (
                                <div className="text-[10px] text-gray-400 text-right pt-1 border-t border-gray-200/50 dark:border-base-300">
                                    via {updateInfo.source}
                                </div>
                            )}
                        </div>
                    </div>
                </ModalDialog>
            </div>
        </motion.div>
    );
}

export default Settings;
