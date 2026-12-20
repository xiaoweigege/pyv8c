() => ({
    navigator: {
        user_agent: navigator.userAgent,
        app_version: navigator.appVersion,
        vendor: navigator.vendor,
        platform: navigator.platform,
        webdriver: navigator.webdriver,
        on_line: navigator.onLine,
    },
    device: {
        hardware_concurrency: navigator.hardwareConcurrency,
        device_memory: navigator.deviceMemory,
        max_touch_points: navigator.maxTouchPoints,
    },
    locale: {
        language: navigator.language,
        languages: [...navigator.languages],
        timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    },
    viewport: {
        width: innerWidth,
        height: innerHeight,
        outer_width: outerWidth,
        outer_height: outerHeight,
        device_scale_factor: devicePixelRatio,
    },
    screen: {
        width: screen.width,
        height: screen.height,
        avail_width: screen.availWidth,
        avail_height: screen.availHeight,
        color_depth: screen.colorDepth,
        pixel_depth: screen.pixelDepth,
    },
})
