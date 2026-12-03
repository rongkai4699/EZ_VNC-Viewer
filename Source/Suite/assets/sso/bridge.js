// Only the supplied SSO script uses this small jQuery-compatible adapter.
// Verification travels through the native HTTPS client to avoid CORS restrictions.
window.$ = function (ready) {
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", ready);
    else ready();
};
$.ajax = function (options) {
    if (options.url === InxSSO.baseAddr + "/api/SSO/LogAPI") {
        // The supplied diagnostic messages contain tokens. Do not transmit them.
        if (options.success) options.success(true);
        return;
    }
    if (options.url !== InxSSO.baseAddr + "/api/SSO/VerifyToken") return;
    const attempt = new URL(location.href).searchParams.get("attempt");
    fetch("/verify?attempt=" + encodeURIComponent(attempt), {
        method: "POST", headers: {"Content-Type": "application/json"}, body: options.data
    }).then(async response => {
        const result = await response.json();
        if (!response.ok) throw result;
        if (options.success) options.success(result);
    }).catch(() => {
        if (options.error) options.error({responseJSON: {Message: "SSO 驗證失敗，請重新登入。"}});
    });
};
// The original script logs the full token/userInfo to the console.
console.log = function () {};
