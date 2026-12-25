import React, { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import {
    Timer,
    RotateCcw,
    Save,
    Check,
    Sparkles,
    RadioTower,
} from "lucide-react";
import { StreamTimeoutConfig } from "../../types/config";
import { request as invoke } from "../../utils/request";
import { showToast } from "../common/ToastContainer";

interface TimeoutSettingsProps {
    streamConfig?: StreamTimeoutConfig;
    onStreamChange: (config: StreamTimeoutConfig) => void;
    onSave?: () => Promise<void> | void;
}

const DEFAULT_STREAM: Required<StreamTimeoutConfig> = {
    initial_ttft_secs: 180,
    transition_secs: 180,
    streaming_sliding_secs: 120,
    gateway_request_budget_secs: 270,
    allow_extended_ttft_budget: false,
};

type StreamField =
    | "initial_ttft_secs"
    | "transition_secs"
    | "streaming_sliding_secs"
    | "gateway_request_budget_secs";

export const TimeoutSettings: React.FC<TimeoutSettingsProps> = ({
    streamConfig,
    onStreamChange,
    onSave,
}) => {
    const { t } = useTranslation();
    const [isSaving, setIsSaving] = useState(false);
    const [savedSuccessfully, setSavedSuccessfully] = useState(false);

    const [streamRaw, setStreamRaw] = useState<Record<StreamField, string>>(() => ({
        initial_ttft_secs: String(streamConfig?.initial_ttft_secs ?? DEFAULT_STREAM.initial_ttft_secs),
        transition_secs: String(streamConfig?.transition_secs ?? DEFAULT_STREAM.transition_secs),
        streaming_sliding_secs: String(streamConfig?.streaming_sliding_secs ?? DEFAULT_STREAM.streaming_sliding_secs),
        gateway_request_budget_secs: String(
            streamConfig?.gateway_request_budget_secs ?? DEFAULT_STREAM.gateway_request_budget_secs,
        ),
    }));

    useEffect(() => {
        setStreamRaw({
            initial_ttft_secs: String(streamConfig?.initial_ttft_secs ?? DEFAULT_STREAM.initial_ttft_secs),
            transition_secs: String(streamConfig?.transition_secs ?? DEFAULT_STREAM.transition_secs),
            streaming_sliding_secs: String(streamConfig?.streaming_sliding_secs ?? DEFAULT_STREAM.streaming_sliding_secs),
            gateway_request_budget_secs: String(
                streamConfig?.gateway_request_budget_secs ?? DEFAULT_STREAM.gateway_request_budget_secs,
            ),
        });
    }, [
        streamConfig?.initial_ttft_secs,
        streamConfig?.transition_secs,
        streamConfig?.streaming_sliding_secs,
        streamConfig?.gateway_request_budget_secs,
    ]);

    const parseStream = (field: StreamField): number => {
        const val = parseInt(streamRaw[field], 10);
        return isNaN(val) ? DEFAULT_STREAM[field] : val;
    };

    const allowExtendedTtftBudget =
        streamConfig?.allow_extended_ttft_budget ?? DEFAULT_STREAM.allow_extended_ttft_budget;

    const mergedStream = (overrides: Partial<StreamTimeoutConfig> = {}): StreamTimeoutConfig => ({
        initial_ttft_secs: parseStream("initial_ttft_secs"),
        transition_secs: parseStream("transition_secs"),
        streaming_sliding_secs: parseStream("streaming_sliding_secs"),
        gateway_request_budget_secs: parseStream("gateway_request_budget_secs"),
        allow_extended_ttft_budget: allowExtendedTtftBudget,
        ...overrides,
    });

    // 统一首字延迟（TTFT）的生效值由后端计算下发，前端不复刻派生常量。
    const [firstByte, setFirstByte] = useState<{
        text: number;
        image: number;
        video: number;
        aux: number;
        cap: number;
    } | null>(null);
    useEffect(() => {
        let cancelled = false;
        invoke("get_effective_first_byte_timeouts")
            .then((res: any) => {
                if (!cancelled && res && typeof res.text === "number") {
                    setFirstByte(res);
                }
            })
            .catch(() => {
                // Web / 非 Tauri 运行模式：不展示派生行
            });
        return () => {
            cancelled = true;
        };
    }, [
        streamConfig?.initial_ttft_secs,
        streamConfig?.gateway_request_budget_secs,
        streamConfig?.allow_extended_ttft_budget,
    ]);

    const handleStreamInput = (field: StreamField, text: string) => {
        const filtered = text.replace(/[^0-9]/g, "");
        setStreamRaw((prev) => ({ ...prev, [field]: filtered }));
        if (filtered !== "") {
            const num = parseInt(filtered, 10);
            if (!isNaN(num) && num > 0) {
                onStreamChange(mergedStream({ [field]: num }));
            }
        }
    };

    const handleStreamBlur = (field: StreamField) => {
        const parsed = parseInt(streamRaw[field], 10);
        if (streamRaw[field] === "" || Number.isNaN(parsed) || parsed <= 0) {
            setStreamRaw((prev) => ({ ...prev, [field]: String(DEFAULT_STREAM[field]) }));
            onStreamChange(mergedStream({ [field]: DEFAULT_STREAM[field] }));
            return;
        }
        if (field === "gateway_request_budget_secs") {
            const clamped = Math.min(Math.max(parsed, 60), 3600);
            setStreamRaw((prev) => ({ ...prev, [field]: String(clamped) }));
            onStreamChange(mergedStream({ gateway_request_budget_secs: clamped }));
        }
    };

    const handleResetDefaults = () => {
        setStreamRaw({
            initial_ttft_secs: String(DEFAULT_STREAM.initial_ttft_secs),
            transition_secs: String(DEFAULT_STREAM.transition_secs),
            streaming_sliding_secs: String(DEFAULT_STREAM.streaming_sliding_secs),
            gateway_request_budget_secs: String(DEFAULT_STREAM.gateway_request_budget_secs),
        });
        onStreamChange({ ...DEFAULT_STREAM });
        showToast(t("proxy.stream_timeouts.toast_reset", { defaultValue: "已恢复超时默认值" }), "info");
    };

    const handleSave = async () => {
        setIsSaving(true);
        try {
            if (onSave) {
                await onSave();
            }
            setSavedSuccessfully(true);
            showToast(t("common.success", { defaultValue: "设置已保存" }), "success");
            setTimeout(() => setSavedSuccessfully(false), 2000);
        } catch (error) {
            console.error("保存超时设置失败:", error);
            showToast(t("common.error", { defaultValue: "保存失败" }), "error");
        } finally {
            setIsSaving(false);
        }
    };

    const numberField = (
        value: string,
        placeholder: number,
        unit: string,
        onChange: (text: string) => void,
        onBlur: () => void,
    ) => (
        <div className="flex items-center gap-2">
            <input
                type="text"
                inputMode="numeric"
                placeholder={String(placeholder)}
                value={value}
                onChange={(e) => onChange(e.target.value)}
                onBlur={onBlur}
                className="w-full px-3 py-1.5 border border-gray-300 dark:border-base-300 rounded-lg bg-white dark:bg-base-100 text-xs font-mono font-semibold text-gray-900 dark:text-base-content focus:ring-2 focus:ring-blue-500/20 focus:border-blue-500"
            />
            <span className="text-xs text-gray-500 font-medium shrink-0">{unit}</span>
        </div>
    );

    const fieldCard = (
        icon: React.ReactNode,
        title: string,
        desc: string,
        inputs: React.ReactNode,
    ) => (
        <div className="p-3.5 bg-gray-50/70 dark:bg-base-200/60 rounded-xl border border-gray-200/70 dark:border-base-300 flex flex-col justify-between space-y-3">
            <div className="space-y-1.5">
                <span className="text-xs font-bold text-gray-900 dark:text-white flex items-center gap-1.5">
                    {icon}
                    {title}
                </span>
                <p className="text-[11px] text-gray-500 dark:text-gray-400 leading-normal">{desc}</p>
            </div>
            <div className="space-y-2">{inputs}</div>
        </div>
    );

    const sectionTitle = (icon: React.ReactNode, text: string) => (
        <div className="flex items-center gap-1.5 pt-1 text-[11px] font-bold uppercase tracking-wide text-gray-500 dark:text-gray-400">
            {icon}
            {text}
        </div>
    );

    const seconds = t("common.seconds", { defaultValue: "秒" });

    return (
        <div className="space-y-4 text-gray-800 dark:text-gray-200">
            <div className="p-3 bg-sky-50/70 dark:bg-sky-950/20 rounded-xl border border-sky-200/70 dark:border-sky-800/40 text-xs leading-relaxed space-y-1">
                <div className="font-semibold text-sky-900 dark:text-sky-300 flex items-center gap-1.5">
                    <Sparkles size={14} className="text-sky-600 dark:text-sky-400" />
                    {t("proxy.timeouts.banner_title")}
                </div>
                <p className="text-gray-600 dark:text-gray-400">{t("proxy.timeouts.banner_desc")}</p>
            </div>

            {sectionTitle(<RadioTower size={13} className="text-purple-500" />, t("proxy.timeouts.section_stream"))}
            <p className="text-[11px] text-gray-500 dark:text-gray-400 leading-normal">
                {t("proxy.timeouts.stream_desc")}
            </p>
            <div className="grid grid-cols-1 md:grid-cols-3 gap-3.5">
                {fieldCard(
                    <Timer size={14} className="text-blue-500" />,
                    t("proxy.stream_timeouts.ttft_title"),
                    t("proxy.stream_timeouts.ttft_desc"),
                    numberField(
                        streamRaw.initial_ttft_secs,
                        DEFAULT_STREAM.initial_ttft_secs,
                        seconds,
                        (text) => handleStreamInput("initial_ttft_secs", text),
                        () => handleStreamBlur("initial_ttft_secs"),
                    ),
                )}
                {fieldCard(
                    <Timer size={14} className="text-purple-500" />,
                    t("proxy.stream_timeouts.transition_title"),
                    t("proxy.stream_timeouts.transition_desc"),
                    numberField(
                        streamRaw.transition_secs,
                        DEFAULT_STREAM.transition_secs,
                        seconds,
                        (text) => handleStreamInput("transition_secs", text),
                        () => handleStreamBlur("transition_secs"),
                    ),
                )}
                {fieldCard(
                    <Timer size={14} className="text-emerald-500" />,
                    t("proxy.stream_timeouts.sliding_title"),
                    t("proxy.stream_timeouts.sliding_desc"),
                    numberField(
                        streamRaw.streaming_sliding_secs,
                        DEFAULT_STREAM.streaming_sliding_secs,
                        seconds,
                        (text) => handleStreamInput("streaming_sliding_secs", text),
                        () => handleStreamBlur("streaming_sliding_secs"),
                    ),
                )}
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
                {fieldCard(
                    <Timer size={14} className="text-amber-500" />,
                    t("proxy.stream_timeouts.gateway_budget_title", {
                        defaultValue: "全局请求总预算",
                    }),
                    t("proxy.stream_timeouts.gateway_budget_desc", {
                        defaultValue:
                            "单条客户端请求在网关内的最大端到端预算（默认 270 秒，抢在 300 秒客户端看门狗前返回结构化 504；范围 60–3600 秒）。",
                    }),
                    <>
                        {numberField(
                            streamRaw.gateway_request_budget_secs,
                            DEFAULT_STREAM.gateway_request_budget_secs,
                            seconds,
                            (text) => handleStreamInput("gateway_request_budget_secs", text),
                            () => handleStreamBlur("gateway_request_budget_secs"),
                        )}
                        {parseStream("gateway_request_budget_secs") > 270 && !allowExtendedTtftBudget && (
                            <p className="text-[10px] text-amber-600 dark:text-amber-400 leading-normal">
                                {t("proxy.stream_timeouts.gateway_budget_capped_hint", {
                                    defaultValue:
                                        "超过 270 秒的预算需开启右侧“放开 180s/270s 安全上限”开关才会对运行时与首字等待生效。",
                                })}
                            </p>
                        )}
                    </>,
                )}
                {fieldCard(
                    <Sparkles size={14} className="text-indigo-500" />,
                    t("proxy.stream_timeouts.extended_ceiling_title", {
                        defaultValue: "允许突破 180s/270s 首字安全上限",
                    }),
                    t("proxy.stream_timeouts.extended_ceiling_desc", {
                        defaultValue:
                            "默认关闭以保护普通 IDE/CLI 客户端免于 180s/300s 看门狗静默断连；仅建议在自建 SSE 保活反代或超长工具调用网关环境下开启。",
                    }),
                    <>
                        <div className="flex items-center justify-between gap-2">
                            <button
                                type="button"
                                role="switch"
                                aria-checked={allowExtendedTtftBudget}
                                onClick={() =>
                                    onStreamChange(
                                        mergedStream({
                                            allow_extended_ttft_budget: !allowExtendedTtftBudget,
                                        }),
                                    )
                                }
                                className={`inline-flex items-center gap-2 px-3 py-1.5 rounded-full text-xs font-semibold transition-all cursor-pointer border ${
                                    allowExtendedTtftBudget
                                        ? "bg-amber-500/15 text-amber-700 dark:text-amber-300 border-amber-500/30 hover:bg-amber-500/20"
                                        : "bg-gray-200/70 dark:bg-base-300/60 text-gray-600 dark:text-gray-400 border-gray-300/70 dark:border-base-300 hover:bg-gray-200 dark:hover:bg-base-300"
                                }`}
                            >
                                <span
                                    className={`w-2 h-2 rounded-full ${
                                        allowExtendedTtftBudget
                                            ? "bg-amber-500"
                                            : "bg-gray-400 dark:bg-gray-500"
                                    }`}
                                />
                                {allowExtendedTtftBudget
                                    ? t("proxy.stream_timeouts.extended_ceiling_on", {
                                          defaultValue: "已放宽（随全局预算生效）",
                                      })
                                    : t("proxy.stream_timeouts.extended_ceiling_off", {
                                          defaultValue: "已关闭（默认 180s/270s 安全线）",
                                      })}
                            </button>
                        </div>
                        <p className="text-[10px] text-gray-500 dark:text-gray-400 leading-normal">
                            {t("proxy.stream_timeouts.extended_ceiling_hint", {
                                defaultValue:
                                    "保存后立即生效；也可通过 ANTIGRAVITY_GATEWAY_REQUEST_BUDGET_SECS 环境变量覆盖。",
                            })}
                        </p>
                    </>,
                )}
            </div>

            {firstByte && (
                <div className="p-3 bg-purple-50/70 dark:bg-purple-950/20 rounded-lg text-[11px] text-purple-900 dark:text-purple-300">
                    {t("proxy.timeouts.first_byte_effective", {
                        text: firstByte.text,
                        image: firstByte.image,
                        video: firstByte.video,
                        aux: firstByte.aux,
                        cap: firstByte.cap,
                    })}
                </div>
            )}

            <div className="flex items-center justify-between pt-2 border-t border-gray-200/60 dark:border-base-300/60">
                <button
                    type="button"
                    onClick={handleResetDefaults}
                    className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white bg-gray-100 dark:bg-base-200 hover:bg-gray-200 dark:hover:bg-base-300 rounded-lg transition-colors cursor-pointer"
                >
                    <RotateCcw size={13} />
                    {t("proxy.stream_timeouts.btn_reset", { defaultValue: "恢复默认值" })}
                </button>

                {onSave && (
                    <button
                        type="button"
                        onClick={handleSave}
                        disabled={isSaving}
                        className={`inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-medium text-white rounded-lg transition-all cursor-pointer ${
                            savedSuccessfully ? "bg-emerald-600 hover:bg-emerald-700" : "bg-blue-600 hover:bg-blue-700 shadow-xs"
                        } disabled:opacity-50`}
                    >
                        {savedSuccessfully ? (
                            <>
                                <Check size={13} />
                                {t("common.saved", { defaultValue: "已保存" })}
                            </>
                        ) : (
                            <>
                                <Save size={13} />
                                {isSaving
                                    ? t("common.saving", { defaultValue: "保存中..." })
                                    : t("proxy.stream_timeouts.btn_save", { defaultValue: "保存超时设置" })}
                            </>
                        )}
                    </button>
                )}
            </div>
        </div>
    );
};

export default TimeoutSettings;
