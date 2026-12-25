use serde_json::Value;
use std::collections::HashMap;

/// Choose the first supported OS language when creating a new configuration.
/// Saved configurations keep their explicit language selection.
pub fn default_language() -> String {
    language_from_locales(sys_locale::get_locales()).to_string()
}

fn language_from_locales(locales: impl IntoIterator<Item = impl AsRef<str>>) -> &'static str {
    locales
        .into_iter()
        .find_map(|locale| supported_language(locale.as_ref()))
        .unwrap_or("en")
}

/// Normalize OS locale tags to the identifiers shared by the UI and tray menu.
fn supported_language(locale: &str) -> Option<&'static str> {
    let locale = locale
        .split(['.', '@'])
        .next()?
        .replace('_', "-")
        .to_ascii_lowercase();
    let mut subtags = locale.split('-');
    match subtags.next()? {
        "zh" => Some(match subtags.next() {
            // An explicit script takes precedence over the region (zh-Hans-TW).
            Some("hant" | "tw" | "hk" | "mo") => "zh-TW",
            _ => "zh",
        }),
        "en" => Some("en"),
        "ja" => Some("ja"),
        "tr" => Some("tr"),
        "vi" => Some("vi"),
        "pt" => Some("pt"),
        "ru" => Some("ru"),
        "ko" => Some("ko"),
        "ar" => Some("ar"),
        "es" => Some("es"),
        // The existing Malay translation uses the application's legacy "my" key.
        "ms" | "my" => Some("my"),
        _ => None,
    }
}

/// Normalize OS locale or application configured language tags to the canonical language keys
pub fn normalize_language(locale: &str) -> &'static str {
    supported_language(locale).unwrap_or("en")
}

/// Gateway error diagnostic texts and templates
#[derive(Debug, Clone)]
pub struct GatewayErrorStrings {
    pub label_diagnosis: &'static str,
    pub label_suggestion: &'static str,

    pub account_forbidden_title: &'static str,
    pub account_forbidden_diag: &'static str,
    pub account_forbidden_sug: &'static str,

    pub upstream_network_error_title: &'static str,
    pub upstream_network_error_diag: &'static str,
    pub upstream_network_error_sug: &'static str,

    pub model_not_found_title: &'static str,
    pub model_not_found_diag: &'static str,
    pub model_not_found_sug: &'static str,

    pub rate_limit_title: &'static str,
    pub rate_limit_diag: &'static str,
    pub rate_limit_sug: &'static str,

    pub upstream_error_title: &'static str,
    pub upstream_error_diag: &'static str,
    pub upstream_error_sug: &'static str,
}

pub static GW_ERR_ZH: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "网关诊断:",
    label_suggestion: "建议:",
    account_forbidden_title: "【账号无权限】[{model}]",
    account_forbidden_diag: "上游返回 HTTP 403：当前登录的 agy 账号无权使用该模型，或账号已被停用。上游原始消息：{error}",
    account_forbidden_sug: "请换用其他模型；若所有模型都被拒绝，请检查该账号状态，并用 `agy acp --login` 重新登录。",
    upstream_network_error_title: "【网络请求异常（非服务端故障）】",
    upstream_network_error_diag: "请求上游接口时网络连接失败或未收到响应回报（非网关服务端故障，请排查网络或代理）：{error}",
    upstream_network_error_sug: "请检查系统代理、上游节点连通性或本地网络设置，确保能正常连接上游服务，并在「超时设置」中调整分阶段传输预算。",
    model_not_found_title: "【模型不存在】[{model}]",
    model_not_found_diag: "模型 [{model}] 在上游端点不存在，或当前绑定的账号暂未开通该模型的访问权限。",
    model_not_found_sug: "请核对模型名称，或在网关配置中的「自定义模型映射」将其重定向至可用模型（如 gemini-2.5-flash）。",
    rate_limit_title: "【上游限流 HTTP {status}】",
    rate_limit_diag: "模型 [{model}] 触发上游配额耗尽或频率限制。",
    rate_limit_sug: "请等待额度恢复，或换用其他模型。",
    upstream_error_title: "【上游错误 HTTP {status}】",
    upstream_error_diag: "调用上游模型 [{model}] 发生错误 (HTTP {status})。",
    upstream_error_sug: "请参考 upstream_error 中的详细字段排查原因。",
};

pub static GW_ERR_ZH_TW: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "網關診斷:",
    label_suggestion: "建議:",
    account_forbidden_title: "【帳號無權限】[{model}]",
    account_forbidden_diag: "上游回傳 HTTP 403：目前登入的 agy 帳號無權使用該模型，或帳號已被停用。上游原始訊息：{error}",
    account_forbidden_sug: "請改用其他模型；若所有模型都被拒絕，請檢查該帳號狀態，並用 `agy acp --login` 重新登入。",
    upstream_network_error_title: "【網路請求異常（非服務端故障）】",
    upstream_network_error_diag: "請求上游介面時網路連線失敗或未收到回應回報（非網關服務端故障，請排查網路或代理）：{error}",
    upstream_network_error_sug: "請檢查系統代理、上游節點連線性或本地網路設定，確保能正常連線上游服務，並在「超時設定」中調整分階段傳輸預算。",
    model_not_found_title: "【模型不存在】[{model}]",
    model_not_found_diag: "模型 [{model}] 在上游端點不存在，或目前綁定的帳號暫未開通該模型的存取權限。",
    model_not_found_sug: "請核對模型名稱，或在網關設定中的「自訂模型對應」將其重新導向至可用模型（如 gemini-2.5-flash）。",
    rate_limit_title: "【上游限流 HTTP {status}】",
    rate_limit_diag: "模型 [{model}] 觸發上游配額耗盡或頻率限制。",
    rate_limit_sug: "請等待額度恢復，或改用其他模型。",
    upstream_error_title: "【上游錯誤 HTTP {status}】",
    upstream_error_diag: "呼叫上游模型 [{model}] 發生錯誤 (HTTP {status})。",
    upstream_error_sug: "請參考 upstream_error 中的詳細欄位排查原因。",
};

pub static GW_ERR_EN: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "Gateway Diagnosis:",
    label_suggestion: "Suggestion:",
    account_forbidden_title: "[Account Not Permitted] [{model}]",
    account_forbidden_diag: "Upstream returned HTTP 403: the signed-in agy account may not use this model, or the account is disabled. Upstream message: {error}",
    account_forbidden_sug: "Try another model. If every model is refused, check the account and sign in again with `agy acp --login`.",
    upstream_network_error_title: "[Network Request Exception (Non-Server Fault)]",
    upstream_network_error_diag: "Network connection failed or no response received when sending request to upstream (not a gateway server fault, please check network or proxy): {error}",
    upstream_network_error_sug: "Please check system proxy, upstream connectivity, or local network settings to ensure proper connection, and adjust staged timeout budgets in Timeout Settings if needed.",
    model_not_found_title: "[Model Not Found] [{model}]",
    model_not_found_diag: "Model [{model}] does not exist on upstream endpoint, or the bound account lacks access permission.",
    model_not_found_sug: "Please verify model name, or redirect it to an available model in Custom Model Mapping (such as gemini-2.5-flash).",
    rate_limit_title: "[Upstream Rate Limit HTTP {status}]",
    rate_limit_diag: "Model [{model}] exceeded upstream quota or request rate limit.",
    rate_limit_sug: "Wait for the quota to recover, or use another model.",
    upstream_error_title: "[Upstream Error HTTP {status}]",
    upstream_error_diag: "An error occurred while calling upstream model [{model}] (HTTP {status}).",
    upstream_error_sug: "Please inspect details in upstream_error to identify the root cause.",
};

pub static GW_ERR_JA: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "ゲートウェイ診断:",
    label_suggestion: "提案:",
    account_forbidden_title: "【アカウント権限なし】[{model}]",
    account_forbidden_diag: "上流が HTTP 403 を返しました。ログイン中の agy アカウントにこのモデルの権限がないか、アカウントが停止されています。上流のメッセージ: {error}",
    account_forbidden_sug: "別のモデルを試してください。すべてのモデルが拒否される場合は、アカウントの状態を確認し、`agy acp --login` で再ログインしてください。",
    upstream_network_error_title: "【ネットワーク接続異常（非サーバー障害）】",
    upstream_network_error_diag: "上流APIへの接続に失敗したか、応答を受信できませんでした（ゲートウェイ自体の障害ではありません）: {error}",
    upstream_network_error_sug: "システムプロキシ、上流接続、またはローカルネットワーク設定を確認し、「タイムアウト設定」で各段階の転送予算を調整してください。",
    model_not_found_title: "【モデルが存在しません】[{model}]",
    model_not_found_diag: "モデル [{model}] は上流エンドポイントに存在しないか、紐付けられたアカウントにアクセス権がありません。",
    model_not_found_sug: "モデル名を確認するか、「カスタムモデルマッピング」で利用可能なモデル（gemini-2.5-flashなど）にリダイレクトしてください。",
    rate_limit_title: "【上流レート制限 HTTP {status}】",
    rate_limit_diag: "モデル [{model}] の上流クォータが枯渇したか、レート制限に達しました。",
    rate_limit_sug: "クォータの回復を待つか、別のモデルを使用してください。",
    upstream_error_title: "【上流エラー HTTP {status}】",
    upstream_error_diag: "上流モデル [{model}] の呼び出し中にエラーが発生しました (HTTP {status})。",
    upstream_error_sug: "upstream_error の詳細情報を確認して原因を特定してください。",
};

pub static GW_ERR_KO: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "게이트웨이 진단:",
    label_suggestion: "제안:",
    account_forbidden_title: "【계정 권한 없음】[{model}]",
    account_forbidden_diag: "업스트림이 HTTP 403을 반환했습니다. 로그인된 agy 계정에 이 모델 권한이 없거나 계정이 정지되었습니다. 업스트림 메시지: {error}",
    account_forbidden_sug: "다른 모델을 사용해 보세요. 모든 모델이 거부되면 계정 상태를 확인하고 `agy acp --login`으로 다시 로그인하세요.",
    upstream_network_error_title: "【네트워크 연결 오류 (서버 오류 아님)】",
    upstream_network_error_diag: "업스트림 인터페이스 연결에 실패했거나 응답을 받지 못했습니다 (게이트웨이 서버 오류 아님): {error}",
    upstream_network_error_sug: "시스템 프록시 및 로컬 네트워크 연결을 확인하고 필요 시 「타임아웃 설정」에서 전송 예산을 조정하세요.",
    model_not_found_title: "【모델이 존재하지 않음】[{model}]",
    model_not_found_diag: "모델 [{model}] 이 업스트림에 존재하지 않거나 계정에 접근 권한이 없습니다.",
    model_not_found_sug: "모델명을 확인하거나 「사용자 지정 모델 매핑」에서 사용 가능한 모델로 리디렉션하세요.",
    rate_limit_title: "【업스트림 속도 제한 HTTP {status}】",
    rate_limit_diag: "모델 [{model}] 의 쿼터가 소진되었거나 요청 빈도 제한을 초과했습니다.",
    rate_limit_sug: "할당량이 회복될 때까지 기다리거나 다른 모델을 사용하세요.",
    upstream_error_title: "【업스트림 오류 HTTP {status}】",
    upstream_error_diag: "업스트림 모델 [{model}] 호출 중 오류가 발생했습니다 (HTTP {status}).",
    upstream_error_sug: "upstream_error 세부 항목을 확인하여 원인을 파악하세요.",
};

pub static GW_ERR_ES: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "Diagnóstico del gateway:",
    label_suggestion: "Sugerencia:",
    account_forbidden_title: "[Cuenta sin permiso] [{model}]",
    account_forbidden_diag: "El upstream devolvió HTTP 403: la cuenta agy conectada no puede usar este modelo o está desactivada. Mensaje del upstream: {error}",
    account_forbidden_sug: "Pruebe otro modelo. Si se rechazan todos, revise la cuenta e inicie sesión de nuevo con `agy acp --login`.",
    upstream_network_error_title: "【Excepción de red (no es fallo del servidor)】",
    upstream_network_error_diag: "Fallo de conexión de red o no se recibió respuesta del upstream (no es fallo del gateway): {error}",
    upstream_network_error_sug: "Revise el proxy del sistema, la conectividad o la red local, y ajuste los presupuestos de tiempo de espera si es necesario.",
    model_not_found_title: "【Modelo no encontrado】[{model}]",
    model_not_found_diag: "El modelo [{model}] no existe en el upstream o la cuenta no tiene permisos asignados.",
    model_not_found_sug: "Verifique el nombre o rediríjalo a un modelo disponible en «Mapeo de modelos personalizados».",
    rate_limit_title: "【Límite de velocidad upstream HTTP {status}】",
    rate_limit_diag: "El modelo [{model}] agotó su cuota o superó el límite de frecuencia.",
    rate_limit_sug: "Espere a que se recupere la cuota o use otro modelo.",
    upstream_error_title: "【Error upstream HTTP {status}】",
    upstream_error_diag: "Ocurrió un error al llamar al modelo upstream [{model}] (HTTP {status}).",
    upstream_error_sug: "Consulte los detalles en upstream_error para diagnosticar la causa.",
};

pub static GW_ERR_RU: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "Диагностика шлюза:",
    label_suggestion: "Рекомендация:",
    account_forbidden_title: "[Нет прав у аккаунта] [{model}]",
    account_forbidden_diag: "Вышестоящий сервис вернул HTTP 403: текущий аккаунт agy не имеет доступа к этой модели или отключён. Сообщение: {error}",
    account_forbidden_sug: "Попробуйте другую модель. Если отклоняются все модели, проверьте аккаунт и войдите заново через `agy acp --login`.",
    upstream_network_error_title: "【Сетевая ошибка (не является сбоем сервера)】",
    upstream_network_error_diag: "Сбой сетевого подключения к вышестоящему сервису или ответ не получен (шлюз исправен): {error}",
    upstream_network_error_sug: "Проверьте системный прокси и локальное подключение к сети, при необходимости настройте таймауты.",
    model_not_found_title: "【Модель не найдена】[{model}]",
    model_not_found_diag: "Модель [{model}] не найдена в вышестоящей службе или у аккаунта нет прав доступа к ней.",
    model_not_found_sug: "Проверьте имя модели или перенаправьте её на доступную в «Пользовательском сопоставлении моделей».",
    rate_limit_title: "【Ограничение частоты запросов HTTP {status}】",
    rate_limit_diag: "Для модели [{model}] исчерпана квота или превышен лимит частоты вызовов.",
    rate_limit_sug: "Дождитесь восстановления квоты или используйте другую модель.",
    upstream_error_title: "【Ошибка вышестоящего сервиса HTTP {status}】",
    upstream_error_diag: "Произошла ошибка при вызове вышестоящей модели [{model}] (HTTP {status}).",
    upstream_error_sug: "Ознакомьтесь с подробностями в поле upstream_error для выявления причины.",
};

pub static GW_ERR_PT: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "Diagnóstico do gateway:",
    label_suggestion: "Sugestão:",
    account_forbidden_title: "[Conta sem permissão] [{model}]",
    account_forbidden_diag: "O upstream retornou HTTP 403: a conta agy conectada não pode usar este modelo ou está desativada. Mensagem do upstream: {error}",
    account_forbidden_sug: "Tente outro modelo. Se todos forem recusados, verifique a conta e entre novamente com `agy acp --login`.",
    upstream_network_error_title: "【Exceção de rede (não é falha do servidor)】",
    upstream_network_error_diag: "Falha na conexão de rede com o serviço upstream ou nenhuma resposta foi recebida: {error}",
    upstream_network_error_sug: "Verifique o proxy do sistema ou as configurações de rede local e ajuste os limites de tempo limite.",
    model_not_found_title: "【Modelo não encontrado】[{model}]",
    model_not_found_diag: "O modelo [{model}] não existe no upstream ou a conta vinculada não possui permissão de acesso.",
    model_not_found_sug: "Verifique o nome do modelo ou redirecione-o para um modelo disponível no mapeamento personalizado.",
    rate_limit_title: "【Limite de taxa upstream HTTP {status}】",
    rate_limit_diag: "O modelo [{model}] esgotou a cota ou excedeu o limite de requisições.",
    rate_limit_sug: "Aguarde a recuperação da cota ou use outro modelo.",
    upstream_error_title: "【Erro upstream HTTP {status}】",
    upstream_error_diag: "Ocorreu um erro ao chamar o modelo upstream [{model}] (HTTP {status}).",
    upstream_error_sug: "Consulte os detalhes em upstream_error para diagnosticar a causa.",
};

pub static GW_ERR_TR: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "Ağ Geçidi Teşhisi:",
    label_suggestion: "Öneri:",
    account_forbidden_title: "[Hesap Yetkisiz] [{model}]",
    account_forbidden_diag: "Yukarı akış HTTP 403 döndürdü: oturum açmış agy hesabı bu modeli kullanamıyor veya devre dışı. Yukarı akış mesajı: {error}",
    account_forbidden_sug: "Başka bir model deneyin. Tüm modeller reddediliyorsa hesabı kontrol edin ve `agy acp --login` ile yeniden oturum açın.",
    upstream_network_error_title: "【Ağ İsteği İstisnası (Sunucu Hatası Değil)】",
    upstream_network_error_diag: "Yukarı akış servisine bağlanılamadı veya yanıt alınamadı (ağ geçidi sunucu arızası değildir): {error}",
    upstream_network_error_sug: "Sistem proxy'sini ve yerel ağ bağlantınızı kontrol edin, gerekirse zaman aşımı sürelerini düzenleyin.",
    model_not_found_title: "【Model Bulunamadı】[{model}]",
    model_not_found_diag: "[{model}] modeli yukarı akış uç noktasında mevcut değil veya bağlı hesabın erişim izni yok.",
    model_not_found_sug: "Model adını doğrulayın veya Özel Model Eşleme üzerinden kullanılabilir bir modele yönlendirin.",
    rate_limit_title: "【Yukarı Akış İstek Sınırı HTTP {status}】",
    rate_limit_diag: "[{model}] modelinin kotası tükendi veya istek sıklık sınırı aşıldı.",
    rate_limit_sug: "Kotanın yenilenmesini bekleyin veya başka bir model kullanın.",
    upstream_error_title: "【Yukarı Akış Hatası HTTP {status}】",
    upstream_error_diag: "Yukarı akış modeli [{model}] çağrılırken hata oluştu (HTTP {status}).",
    upstream_error_sug: "Nedeni tespit etmek için upstream_error alanındaki ayrıntıları inceleyin.",
};

pub static GW_ERR_VI: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "Chẩn đoán cổng:",
    label_suggestion: "Đề xuất:",
    account_forbidden_title: "[Tài khoản không có quyền] [{model}]",
    account_forbidden_diag: "Upstream trả về HTTP 403: tài khoản agy đang đăng nhập không được dùng mô hình này hoặc đã bị vô hiệu hóa. Thông báo từ upstream: {error}",
    account_forbidden_sug: "Hãy thử mô hình khác. Nếu mọi mô hình đều bị từ chối, hãy kiểm tra tài khoản và đăng nhập lại bằng `agy acp --login`.",
    upstream_network_error_title: "【Lỗi yêu cầu mạng (Không phải lỗi máy chủ)】",
    upstream_network_error_diag: "Kết nối mạng đến dịch vụ upstream thất bại hoặc không nhận được phản hồi (không phải lỗi máy chủ cổng): {error}",
    upstream_network_error_sug: "Vui lòng kiểm tra proxy hệ thống và mạng cục bộ, điều chỉnh ngân sách thời gian chờ nếu cần.",
    model_not_found_title: "【Mô hình không tồn tại】[{model}]",
    model_not_found_diag: "Mô hình [{model}] không tồn tại trên upstream hoặc tài khoản chưa được cấp quyền truy cập.",
    model_not_found_sug: "Kiểm tra tên mô hình hoặc chuyển hướng sang mô hình có sẵn trong Ánh xạ Mô hình Tùy chỉnh.",
    rate_limit_title: "【Giới hạn tần suất upstream HTTP {status}】",
    rate_limit_diag: "Mô hình [{model}] đã hết hạn ngạch hoặc vượt quá giới hạn tần suất.",
    rate_limit_sug: "Hãy chờ hạn mức phục hồi hoặc dùng mô hình khác.",
    upstream_error_title: "【Lỗi upstream HTTP {status}】",
    upstream_error_diag: "Đã xảy ra lỗi khi gọi mô hình upstream [{model}] (HTTP {status}).",
    upstream_error_sug: "Vui lòng kiểm tra chi tiết trong upstream_error để xác định nguyên nhân.",
};

pub static GW_ERR_AR: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "تشخيص البوابة:",
    label_suggestion: "اقتراح:",
    account_forbidden_title: "[الحساب غير مخوّل] [{model}]",
    account_forbidden_diag: "أعادت الخدمة الأصلية HTTP 403: حساب agy الحالي لا يملك صلاحية استخدام هذا النموذج أو أنه معطّل. الرسالة الأصلية: {error}",
    account_forbidden_sug: "جرّب نموذجًا آخر. إذا رُفضت كل النماذج فتحقق من الحساب وسجّل الدخول مجددًا عبر `agy acp --login`.",
    upstream_network_error_title: "【استثناء في طلب الشبكة (ليس خطأ في الخادم)】",
    upstream_network_error_diag: "فشل الاتصال بالشبكة مع خدمة المنبع أو لم يتم استلام أي رد (البوابة تعمل بشكل طبيعي): {error}",
    upstream_network_error_sug: "يرجى فحص وكيل النظام والشبكة المحلية وضبط مهلات الانتظار في إعدادات المهلة.",
    model_not_found_title: "【النموذج غير موجود】[{model}]",
    model_not_found_diag: "النموذج [{model}] غير موجود في نقطة نهاية المنبع أو أن الحساب لا يمتلك إذن الوصول.",
    model_not_found_sug: "تحقق من اسم النموذج أو أعد توجيهه إلى نموذج متاح في «تعيين النماذج المخصصة».",
    rate_limit_title: "【حد معدل المنبع HTTP {status}】",
    rate_limit_diag: "استنفد النموذج [{model}] الحصة المتاحة أو تجاوز حد معدل الطلبات.",
    rate_limit_sug: "انتظر حتى تتجدد الحصة أو استخدم نموذجًا آخر.",
    upstream_error_title: "【خطأ في المنبع HTTP {status}】",
    upstream_error_diag: "حدث خطأ أثناء استدعاء نموذج المنبع [{model}] (HTTP {status}).",
    upstream_error_sug: "يرجى فحص التفاصيل في حقل upstream_error لمعرفة السبب الجذري.",
};

pub static GW_ERR_MY: GatewayErrorStrings = GatewayErrorStrings {
    label_diagnosis: "Diagnosis Gerbang:",
    label_suggestion: "Cadangan:",
    account_forbidden_title: "[Akaun Tiada Kebenaran] [{model}]",
    account_forbidden_diag: "Upstream mengembalikan HTTP 403: akaun agy yang dilog masuk tidak boleh menggunakan model ini atau telah dinyahaktifkan. Mesej upstream: {error}",
    account_forbidden_sug: "Cuba model lain. Jika semua model ditolak, semak akaun dan log masuk semula dengan `agy acp --login`.",
    upstream_network_error_title: "【Pengecualian Permintaan Rangkaian (Bukan Ralat Pelayan)】",
    upstream_network_error_diag: "Sambungan rangkaian ke perkhidmatan upstream gagal atau tiada respons diterima (bukan kesalahan pelayan gerbang): {error}",
    upstream_network_error_sug: "Sila periksa proksi sistem dan sambungan rangkaian tempatan, serta laras belanjawan tamat masa jika perlu.",
    model_not_found_title: "【Model Tidak Ditemui】[{model}]",
    model_not_found_diag: "Model [{model}] tidak wujud pada titik akhir upstream atau akaun tidak mempunyai kebenaran akses.",
    model_not_found_sug: "Sahkan nama model atau halakan semula ke model yang tersedia dalam Pemetaan Model Tersuai.",
    rate_limit_title: "【Had Kadar Upstream HTTP {status}】",
    rate_limit_diag: "Model [{model}] telah kehabisan kuota atau melebihi had kekerapan permintaan.",
    rate_limit_sug: "Tunggu kuota pulih atau gunakan model lain.",
    upstream_error_title: "【Ralat Upstream HTTP {status}】",
    upstream_error_diag: "Ralat berlaku semasa memanggil model upstream [{model}] (HTTP {status}).",
    upstream_error_sug: "Sila semak butiran dalam upstream_error untuk mengenal pasti punca masalah.",
};

/// Get gateway error localization texts based on language code
pub fn get_gateway_error_strings(lang: &str) -> &'static GatewayErrorStrings {
    match normalize_language(lang) {
        "zh" => &GW_ERR_ZH,
        "zh-TW" => &GW_ERR_ZH_TW,
        "ja" => &GW_ERR_JA,
        "ko" => &GW_ERR_KO,
        "es" => &GW_ERR_ES,
        "ru" => &GW_ERR_RU,
        "pt" => &GW_ERR_PT,
        "tr" => &GW_ERR_TR,
        "vi" => &GW_ERR_VI,
        "ar" => &GW_ERR_AR,
        "my" => &GW_ERR_MY,
        _ => &GW_ERR_EN,
    }
}

/// Tray text structure
#[derive(Debug, Clone)]
pub struct TrayTexts {
    pub show_window: String,
    pub mini_view: String,
    pub quit: String,
    pub lightweight_mode: String,
}

/// Load translations from JSON
fn load_translations(lang: &str) -> HashMap<String, String> {
    // Map every language the frontend supports (see src/i18n.ts / navbar/constants.ts)
    // so the tray menu follows the in-app language switch. Unknown codes fall back to
    // English, matching the frontend's fallbackLng.
    let json_content = match lang {
        "zh" | "zh-CN" | "zh-Hans" => include_str!("../../../src/locales/zh.json"),
        "zh-TW" | "zh-Hant" => include_str!("../../../src/locales/zh-TW.json"),
        "ja" | "ja-JP" => include_str!("../../../src/locales/ja.json"),
        "tr" | "tr-TR" => include_str!("../../../src/locales/tr.json"),
        "vi" | "vi-VN" => include_str!("../../../src/locales/vi.json"),
        "pt" | "pt-BR" | "pt-PT" => include_str!("../../../src/locales/pt.json"),
        "ru" | "ru-RU" => include_str!("../../../src/locales/ru.json"),
        "ko" | "ko-KR" => include_str!("../../../src/locales/ko.json"),
        "ar" | "ar-SA" => include_str!("../../../src/locales/ar.json"),
        "es" | "es-ES" | "es-MX" => include_str!("../../../src/locales/es.json"),
        "my" | "ms" | "ms-MY" => include_str!("../../../src/locales/my.json"),
        "en" | "en-US" => include_str!("../../../src/locales/en.json"),
        _ => include_str!("../../../src/locales/en.json"),
    };

    let v: Value = serde_json::from_str(json_content).unwrap_or_else(|_| serde_json::json!({}));

    let mut map = HashMap::new();

    if let Some(tray) = v.get("tray").and_then(|t| t.as_object()) {
        for (key, value) in tray {
            if let Some(s) = value.as_str() {
                map.insert(key.clone(), s.to_string());
            }
        }
    }

    map
}

/// Get tray texts (based on language)
pub fn get_tray_texts(lang: &str) -> TrayTexts {
    let t = load_translations(lang);

    TrayTexts {
        show_window: t
            .get("show_window")
            .cloned()
            .unwrap_or_else(|| "Show Main Window".to_string()),
        mini_view: t
            .get("mini_view")
            .cloned()
            .unwrap_or_else(|| "Mini View".to_string()),
        quit: t
            .get("quit")
            .cloned()
            .unwrap_or_else(|| "Quit Application".to_string()),
        lightweight_mode: t
            .get("lightweight_mode")
            .cloned()
            .unwrap_or_else(|| "Lightweight Mode".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{get_tray_texts, language_from_locales};

    #[test]
    fn detects_supported_languages_from_os_locale_tags() {
        for (locale, expected) in [
            ("en-US", "en"),
            ("en-GB", "en"),
            ("ru-RU", "ru"),
            ("ja-JP", "ja"),
            ("tr-TR", "tr"),
            ("vi-VN", "vi"),
            ("pt-BR", "pt"),
            ("pt-PT", "pt"),
            ("ko-KR", "ko"),
            ("ar-SA", "ar"),
            ("es-MX", "es"),
            ("ms-MY", "my"),
            ("RU_ru.UTF-8", "ru"),
            ("es_ES@euro", "es"),
        ] {
            assert_eq!(language_from_locales([locale]), expected, "{locale}");
        }
    }

    #[test]
    fn distinguishes_chinese_scripts_and_regions() {
        for (locale, expected) in [
            ("zh", "zh"),
            ("zh-CN", "zh"),
            ("zh-SG", "zh"),
            ("zh-Hans", "zh"),
            ("zh-Hans-TW", "zh"),
            ("zh-TW", "zh-TW"),
            ("zh-HK", "zh-TW"),
            ("zh-MO", "zh-TW"),
            ("zh-Hant", "zh-TW"),
            ("zh-Hant-CN", "zh-TW"),
        ] {
            assert_eq!(language_from_locales([locale]), expected, "{locale}");
        }
    }

    #[test]
    fn honors_preference_order_and_skips_unsupported_languages() {
        assert_eq!(language_from_locales(["de-DE", "ru-RU", "en-US"]), "ru");
        assert_eq!(language_from_locales(["en-GB", "zh-CN"]), "en");
        assert_eq!(language_from_locales(["zh-TW", "en-US"]), "zh-TW");
    }

    #[test]
    fn falls_back_to_english_without_a_supported_locale() {
        assert_eq!(language_from_locales(Vec::<String>::new()), "en");
        for locale in ["", "C", "POSIX", "C.UTF-8", "de-DE", "fr-FR"] {
            assert_eq!(language_from_locales([locale]), "en", "{locale}");
        }
    }

    #[test]
    fn tray_uses_the_detected_language() {
        let language = language_from_locales(["ru-RU"]);
        let texts = get_tray_texts(language);
        let russian: serde_json::Value =
            serde_json::from_str(include_str!("../../../src/locales/ru.json")).unwrap();
        assert_eq!(texts.quit, russian["tray"]["quit"].as_str().unwrap());
    }
}
