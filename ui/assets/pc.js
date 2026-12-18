// 番茄阅读器 - shared desktop shell.
//
// Injected into every page. It owns the parts of the product that are the same
// everywhere - navigation, theme, keyboard control, the local shelf - so each
// page only has to render its own content.
//
// Design notes that matter when editing this file:
//
//   * The pages were written for a phone WebView and keep their own local
//     storage helpers. This module deliberately uses `localStorage` directly
//     with its own guard, so it can run before (or entirely without) the page
//     scripts and cannot be broken by their initialisation order.
//   * Storage must never take the UI down. Every read and write is guarded, and
//     a failure degrades to an in-memory map for the lifetime of the page.
//   * The loopback origin carries the session cookie, so plain relative URLs
//     and same-origin `fetch` calls are all that is needed. No token is ever
//     read from JavaScript.

(function () {
    "use strict";

    const THEME_KEY = "novelapi_theme_v4"; // shared with the original pages
    const SHELF_KEY = "tomato-reader_shelf_v1";
    const PREFS_KEY = "tomato-reader_prefs_v1";
    // Data written by the pre-rename build (fqpc_*). Read it as a fallback so
    // existing bookshelves/preferences survive the rename; the next write
    // persists under the new key.
    const LEGACY_KEYS = {
        [SHELF_KEY]: "fqpc_shelf_v1",
        [PREFS_KEY]: "fqpc_prefs_v1",
    };
    const VERSION = "1.0.1";
    const SEARCH_HISTORY_KEY = "tomato-reader_search_history_v1";

    const PAGES = {
        "/index.html": { key: "home", chrome: "app", title: "发现" },
        "/": { key: "home", chrome: "app", title: "发现" },
        "/search.html": { key: "search", chrome: "app", title: "搜索" },
        "/library.html": { key: "library", chrome: "app", title: "书架" },
        "/settings.html": { key: "settings", chrome: "app", title: "设置" },
        "/detail.html": { key: "detail", chrome: "app", title: "详情" },
        "/read.html": { key: "read", chrome: "immersive", title: "阅读" },
        "/listen.html": { key: "listen", chrome: "immersive", title: "听书" },
        "/video.html": { key: "video", chrome: "immersive", title: "短剧" },
        "/comic.html": { key: "comic", chrome: "immersive", title: "漫画" },
    };

    const NAV = [
        { href: "/index.html", icon: "fa-compass", label: "发现", page: "home" },
        { href: "/search.html", icon: "fa-magnifying-glass", label: "搜索", page: "search" },
        { href: "/library.html", icon: "fa-book-bookmark", label: "书架", page: "library" },
        { href: "/settings.html", icon: "fa-gear", label: "设置", page: "settings" },
    ];

    const TAB_NAMES = {
        "小说": "read",
        "漫画": "comic",
        "听书": "listen",
        "短剧": "video",
        "漫剧": "video",
    };

    // ------------------------------------------------------------ storage --

    const memory = new Map();

    function readRaw(key) {
        try {
            const value = window.localStorage.getItem(key);
            if (value !== null) return value;
            // Fall back to the pre-rename key and migrate on the fly.
            const legacy = LEGACY_KEYS[key];
            if (legacy) {
                const old = window.localStorage.getItem(legacy);
                if (old !== null) {
                    window.localStorage.setItem(key, old);
                    return old;
                }
            }
            return null;
        } catch (_) {
            return memory.has(key) ? memory.get(key) : null;
        }
    }

    function writeRaw(key, value) {
        try {
            window.localStorage.setItem(key, value);
            memory.delete(key);
        } catch (_) {
            memory.set(key, value);
        }
    }

    function readJSON(key, fallback) {
        const raw = readRaw(key);
        if (!raw) return fallback;
        try {
            const parsed = JSON.parse(raw);
            return parsed && typeof parsed === "object" ? parsed : fallback;
        } catch (_) {
            return fallback;
        }
    }

    function writeJSON(key, value) {
        writeRaw(key, JSON.stringify(value));
    }

    // Recent searches: most-recent-first, capped, persisted via the same
    // try/catch-backed storage helpers as the rest of the shell.
    function searchHistory() {
        const value = readJSON(SEARCH_HISTORY_KEY, []);
        return Array.isArray(value) ? value.filter(x => typeof x === "string" && x.trim()).slice(0, 8) : [];
    }

    function rememberSearch(query) {
        const q = String(query || "").trim();
        if (!q) return;
        const list = searchHistory().filter(x => x !== q);
        list.unshift(q);
        writeJSON(SEARCH_HISTORY_KEY, list.slice(0, 8));
    }

    const shelf = {
        data: readJSON(SHELF_KEY, { history: {}, favorites: {} }),

        all() {
            if (!this.data.history || typeof this.data.history !== "object") this.data.history = {};
            if (!this.data.favorites || typeof this.data.favorites !== "object") this.data.favorites = {};
            return this.data;
        },

        key(entry) {
            return `${entry.source || ""}:${entry.tab || ""}:${entry.id || ""}`;
        },

        historyList() {
            return Object.values(this.all().history).sort((a, b) => (b.at || 0) - (a.at || 0));
        },

        favoritesList() {
            return Object.values(this.all().favorites).sort((a, b) => (b.at || 0) - (a.at || 0));
        },

        migrateLocalFavorites(entries) {
            const store = this.all();
            if (store.localFavoritesMigrated) return;
            for (const entry of entries) {
                const key = this.key(entry);
                if (!store.favorites[key]) {
                    store.favorites[key] = Object.assign({}, entry, { key, at: entry.at || Date.now() });
                }
            }
            store.localFavoritesMigrated = true;
            writeJSON(SHELF_KEY, store);
        },

        // 听书已从独立分类降为小说的一项功能：把旧版以「听书」分类保存的
        // 历史与收藏并入同一本书的「小说」条目，保留较新的访问时间。
        mergeListenTab() {
            const store = this.all();
            if (store.listenTabMergedV2) return;
            for (const bucket of [store.history, store.favorites]) {
                for (const [key, entry] of Object.entries(bucket)) {
                    if (entry.tab !== "听书") continue;
                    const novelKey = `${entry.source || ""}:小说:${entry.id || ""}`;
                    const known = bucket[novelKey];
                    bucket[novelKey] = !known
                        ? Object.assign({}, entry, { key: novelKey, tab: "小说" })
                        : (entry.at || 0) > (known.at || 0)
                            ? Object.assign({}, known, entry, { key: novelKey, tab: "小说" })
                            : known;
                    delete bucket[key];
                }
            }
            store.listenTabMergedV2 = true;
            writeJSON(SHELF_KEY, store);
        },

        isFavorite(entry) {
            return Boolean(this.all().favorites[this.key(entry)]);
        },

        /** Records a visit. Existing metadata is kept: the URL knows the id but
         *  not the title, and losing a known title on every revisit would empty
         *  the shelf of everything but ids. */
        touch(entry) {
            if (!entry || !entry.id) return;
            const store = this.all();
            const key = this.key(entry);
            const prev = store.history[key] || {};
            store.history[key] = Object.assign({}, prev, {
                key,
                source: entry.source || prev.source || "番茄",
                id: entry.id,
                tab: entry.tab || prev.tab || "小说",
                title: entry.title || prev.title || "",
                author: entry.author || prev.author || "",
                cover: entry.cover || prev.cover || "",
                chapter: entry.chapter !== undefined ? entry.chapter : prev.chapter,
                chapterTitle: entry.chapterTitle || prev.chapterTitle || "",
                local: entry.local || prev.local || false,
                chapters: entry.chapters !== undefined ? entry.chapters : prev.chapters,
                at: Date.now(),
            });
            writeJSON(SHELF_KEY, store);
        },

        /** Adds metadata discovered after the visit was recorded. */
        enrich(entry) {
            if (!entry || !entry.id) return;
            const store = this.all();
            const key = this.key(entry);
            const prev = store.history[key];
            const fav = store.favorites[key];
            if (!prev && !fav) return;
            for (const target of [prev, fav]) {
                if (!target) continue;
                if (entry.title) target.title = entry.title;
                if (entry.author) target.author = entry.author;
                if (entry.cover) target.cover = entry.cover;
            }
            writeJSON(SHELF_KEY, store);
        },

        toggleFavorite(entry) {
            const store = this.all();
            const key = this.key(entry);
            if (store.favorites[key]) {
                delete store.favorites[key];
                writeJSON(SHELF_KEY, store);
                return false;
            }
            store.favorites[key] = Object.assign({}, entry, { key, at: Date.now() });
            writeJSON(SHELF_KEY, store);
            return true;
        },

        removeFromHistory(entry) {
            const store = this.all();
            delete store.history[this.key(entry)];
            writeJSON(SHELF_KEY, store);
        },

        clear() {
            this.data = { history: {}, favorites: {}, localFavoritesMigrated: true };
            writeJSON(SHELF_KEY, this.data);
        },
    };

    function bindFavoriteButton(button, getEntry) {
        if (!button || typeof getEntry !== "function") return () => {};

        function currentEntry() {
            const entry = getEntry();
            if (!entry || !entry.id) return null;
            const key = shelf.key(entry);
            const store = shelf.all();
            const historyEntry = store.history[key] || {};
            const favoriteEntry = store.favorites[key] || {};
            return Object.assign({}, favoriteEntry, historyEntry, entry, {
                title: entry.title || historyEntry.title || favoriteEntry.title || "",
                author: entry.author || historyEntry.author || favoriteEntry.author || "",
                cover: entry.cover || historyEntry.cover || favoriteEntry.cover || "",
            });
        }

        function paint() {
            const entry = currentEntry();
            const isFavorite = Boolean(entry && shelf.isFavorite(entry));
            if (entry) {
                const store = shelf.all();
                const key = shelf.key(entry);
                const targets = [store.history[key], store.favorites[key]].filter(Boolean);
                const metadataChanged = targets.some((known) =>
                    (entry.title && entry.title !== known.title)
                    || (entry.author && entry.author !== known.author)
                    || (entry.cover && entry.cover !== known.cover)
                );
                if (metadataChanged) shelf.enrich(entry);
            }
            button.disabled = !entry;
            button.classList.toggle("is-favorite", isFavorite);
            button.title = entry ? (isFavorite ? "取消收藏" : "加入收藏") : "当前内容不可收藏";
            button.setAttribute("aria-label", button.title);
            button.setAttribute("aria-pressed", String(isFavorite));
        }

        button.addEventListener("click", () => {
            const entry = currentEntry();
            if (!entry) return;
            const isFavorite = shelf.toggleFavorite(entry);
            paint();
            toast(isFavorite ? "已加入收藏" : "已取消收藏");
        });
        paint();
        return paint;
    }

    const prefs = {
        data: Object.assign(
            {
                fontScale: 1,
                lineHeight: 1.9,
                volume: 0.9,
                speed: 1,
                autoplayNext: true,
                theme: "light",
                sidebarCollapsed: null,
            },
            readJSON(PREFS_KEY, {})
        ),

        get(name) {
            return this.data[name];
        },

        set(name, value) {
            this.data[name] = value;
            writeJSON(PREFS_KEY, this.data);
            // Mirror into the legacy per-player keys so the audio and video
            // pages (which read their own storage keys) honour the global
            // settings page without needing a page rewrite.
            if (name === "speed") {
                writeRaw("novelapi_audio_speed_v3", String(value));
                writeRaw("novelapi_video_speed_v3", String(value));
            }
            if (name === "autoplayNext") {
                writeRaw("novelapi_audio_autonext_v3", String(value));
            }
            applyPrefs();
            document.dispatchEvent(new CustomEvent("tomato-reader:prefs", { detail: { name, value } }));
        },
    };

    // -------------------------------------------------------------- theme --

    function currentTheme() {
        return readRaw(THEME_KEY) === "dark" ? "dark" : "light";
    }

    function applyTheme(theme) {
        writeRaw(THEME_KEY, theme);
        prefs.set("theme", theme);
        document.body.classList.toggle("dark", theme === "dark");
        const meta = document.querySelector('meta[name="theme-color"]');
        if (meta) meta.setAttribute("content", theme === "dark" ? "#0f141b" : "#eef2f6");
    }

    function applyPrefs() {
        const scale = Number(prefs.get("fontScale")) || 1;
        const lineHeight = Number(prefs.get("lineHeight")) || 1.9;
        // Write the same variables the reader pages consume. Page-level sliders
        // may override these afterwards; the important part is that a single
        // source of truth exists (no body-level shadowing in pc.css).
        document.documentElement.style.setProperty("--reader-font-size", `${Math.round(20 * scale)}px`);
        document.documentElement.style.setProperty("--reader-line-height", String(lineHeight));
    }

    // -------------------------------------------------------------- routes --

    const route = {
        home() {
            return "/index.html";
        },
        search(query) {
            return query ? `/search.html?q=${encodeURIComponent(query)}` : "/search.html";
        },
        detail(source, id, tab) {
            return `/detail.html?source=${encodeURIComponent(source || "番茄")}&book_id=${encodeURIComponent(id)}&tab=${encodeURIComponent(tab || "小说")}`;
        },
        /** Maps a content tab onto the page that can actually play it. 漫剧 is
         *  a series vid and plays through the same chain as 短剧. */
        player(tab, source, bookId, itemId) {
            const target = TAB_NAMES[tab] || "read";
            return `/${target}.html?source=${encodeURIComponent(source || "番茄")}&book_id=${encodeURIComponent(bookId)}&item_id=${encodeURIComponent(itemId || "")}&tab=${encodeURIComponent(tab || "小说")}`;
        },
        /** Where the shelf sends the user back to. */
        resume(entry) {
            if (entry.source === "本地" || String(entry.id || "").startsWith("local-")) {
                return `/read.html?local_id=${encodeURIComponent(entry.id)}`;
            }
            if (entry.chapter) return this.player(entry.tab, entry.source, entry.id, entry.chapter);
            return this.detail(entry.source, entry.id, entry.tab);
        },
    };

    // --------------------------------------------------------------- toast --

    let toastEl = null;
    let toastTimer = 0;

    function toast(message, ms) {
        if (!toastEl) {
            toastEl = document.createElement("div");
            toastEl.className = "pc-toast";
            document.body.appendChild(toastEl);
        }
        toastEl.textContent = message;
        toastEl.classList.add("show");
        window.clearTimeout(toastTimer);
        toastTimer = window.setTimeout(() => toastEl.classList.remove("show"), ms || 2200);
    }

    // -------------------------------------------------------------- chrome --

    function pageInfo() {
        const path = window.location.pathname;
        return PAGES[path] || { key: "other", chrome: "app", title: "番茄阅读器" };
    }

    function el(tag, className, html) {
        const node = document.createElement(tag);
        if (className) node.className = className;
        if (html !== undefined) node.innerHTML = html;
        return node;
    }

    let themeButton = null;

    function paintThemeButton() {
        if (!themeButton) return;
        const dark = currentTheme() === "dark";
        themeButton.innerHTML = `<i class="fa-solid fa-${dark ? "sun" : "moon"}"></i>`;
    }

    function applySidebarState() {
        const immersive = document.body.dataset.pcChrome === "immersive";
        const saved = prefs.get("sidebarCollapsed");
        const collapsed = saved === true || (saved == null && immersive);
        document.body.dataset.pcSidebar = collapsed ? "collapsed" : "expanded";
        const toggle = document.getElementById("pc-side-toggle");
        if (toggle) {
            toggle.title = collapsed ? "展开侧栏" : "收起侧栏";
            toggle.innerHTML = `<i class="fa-solid fa-${collapsed ? "angles-right" : "angles-left"}"></i>` +
                `<span class="pc-nav-label">${collapsed ? "展开" : "收起"}</span>`;
        }
    }

    function toggleSidebar() {
        const collapsed = document.body.dataset.pcSidebar !== "collapsed";
        prefs.set("sidebarCollapsed", collapsed);
        applySidebarState();
    }

    function buildSidebar(info) {
        const nav = el("nav");
        NAV.forEach((item) => {
            const link = el("a", "pc-nav-item");
            link.href = item.href;
            link.innerHTML = `<i class="fa-solid ${item.icon}"></i><span class="pc-nav-label">${item.label}</span>`;
            if (item.page === info.key) link.classList.add("active");
            nav.appendChild(link);
        });

        const aside = el("aside");
        aside.id = "pc-sidebar";
        // No logo/wordmark here: the window title and each page's own heading
        // already identify the app. A second brand block in the rail only eats
        // vertical space above the navigation.
        const toggle = el("button", "pc-nav-item pc-side-toggle");
        toggle.id = "pc-side-toggle";
        toggle.type = "button";
        toggle.title = "收起侧栏";
        toggle.addEventListener("click", toggleSidebar);
        aside.appendChild(toggle);
        aside.appendChild(nav);
        aside.appendChild(el("div", "pc-nav-spacer"));
        return aside;
    }

    function buildTopbar(info) {
        const isDetail = info.key === "detail";
        const back = el("button", isDetail ? "pc-back-label" : "pc-icon-btn",
            isDetail ? '<i class="fa-solid fa-arrow-left"></i> 返回'
                     : '<i class="fa-solid fa-arrow-left"></i>');
        back.type = "button";
        back.title = "返回 (Alt+←)";
        back.addEventListener("click", () => {
            if (window.history.length > 1) {
                window.history.back();
            } else {
                window.location.href = isDetail ? route.search("") : route.home();
            }
        });

        const search = el("div");
        search.id = "pc-search";
        search.innerHTML = '<i class="fa-solid fa-magnifying-glass"></i>' +
            '<input type="search" placeholder="搜索书名、作者、短剧…" aria-label="搜索" autocomplete="off">' +
            '<kbd>Ctrl K</kbd>' +
            '<div class="pc-search-history" id="pc-search-history" hidden></div>';
        const input = search.querySelector("input");
        const historyBox = search.querySelector(".pc-search-history");

        const submitSearch = (query) => {
            const q = String(query || "").trim();
            if (!q) return;
            rememberSearch(q);
            historyBox.hidden = true;
            // Already on the search page: drive its own input so the page's
            // own state (tabs, paging, cache) handles the run.
            if (info.key === "search") {
                const pageInput = document.getElementById("queryInput");
                const button = document.getElementById("searchBtn");
                if (pageInput && button) {
                    pageInput.value = q;
                    button.click();
                    return;
                }
            }
            window.location.href = route.search(q);
        };

        const renderHistory = () => {
            const list = searchHistory();
            if (!list.length) { historyBox.hidden = true; return; }
            historyBox.innerHTML = '<div class="pc-search-history-head">搜索记录<button type="button" data-clear>清空</button></div>' +
                list.map(q => `<button type="button" data-query="${encodeURIComponent(q)}"><i class="fa-solid fa-clock-rotate-left"></i><span></span></button>`).join("");
            // Fill labels via textContent (never innerHTML) to avoid XSS from a
            // previously typed query.
            historyBox.querySelectorAll("button[data-query] span").forEach((span, i) => {
                span.textContent = list[i];
            });
            historyBox.hidden = false;
        };

        historyBox.addEventListener("click", (event) => {
            const clear = event.target.closest("[data-clear]");
            if (clear) {
                writeRaw(SEARCH_HISTORY_KEY, "[]");
                historyBox.hidden = true;
                return;
            }
            const item = event.target.closest("button[data-query]");
            if (item) {
                const q = decodeURIComponent(item.getAttribute("data-query"));
                input.value = q;
                submitSearch(q);
            }
        });

        input.addEventListener("focus", renderHistory);
        input.addEventListener("blur", () => {
            // Delay so a click on a history item registers before we hide.
            window.setTimeout(() => { historyBox.hidden = true; }, 150);
        });
        input.addEventListener("keydown", (event) => {
            if (event.key === "Escape") { historyBox.hidden = true; return; }
            if (event.key !== "Enter") return;
            submitSearch(input.value);
        });

        // On the search page the shell field is the only search box. Pre-fill it
        // from the URL so a Back navigation shows the query that produced the
        // results below.
        if (info.key === "search") {
            input.value = new URLSearchParams(window.location.search).get("q") || "";
        }

        const themeBtn = el("button", "pc-icon-btn", '<i class="fa-solid fa-moon"></i>');
        themeBtn.type = "button";
        themeBtn.title = "切换主题 (Ctrl+D)";
        themeBtn.addEventListener("click", () => {
            applyTheme(currentTheme() === "dark" ? "light" : "dark");
            paintThemeButton();
        });
        themeButton = themeBtn;
        paintThemeButton();

        const title = el("div");
        title.id = "pc-title";
        title.textContent = info.title;

        const bar = el("header");
        bar.id = "pc-topbar";
        bar.appendChild(back);
        bar.appendChild(title);
        bar.appendChild(search);
        bar.appendChild(themeBtn);
        return bar;
    }

    function mount(info) {
        const immersive = info.chrome === "immersive";
        document.body.dataset.pcShell = "1";
        document.body.dataset.pcChrome = info.chrome;
        document.body.dataset.pcPage = info.key;
        document.body.setAttribute("data-pc-chrome-bar", "shown");

        // The pages that ship their own bar keep it out of the way: the desktop
        // bar carries navigation, search and theme in a fixed place.
        const legacy = document.querySelector(".topbar");
        if (legacy && !immersive) legacy.style.display = "none";

        document.body.prepend(buildSidebar(info));
        applySidebarState();

        // Immersive pages already own their own top bar, docked at the top of
        // the window. A second bar stacked on top of it (this one sat at
        // z-index 55 over their z-index 20) hid the very controls - reader
        // settings, chapter list, theme - that the bar exists to offer.
        if (!immersive) document.body.prepend(buildTopbar(info));
        else wireImmersiveChrome();
    }

    /** Immersive pages hide their own bar on idle; reveal it when the pointer
     *  returns to the top edge. The sidebar itself is now manual (see
     *  applySidebarState), so this only drives the page's own chrome. */
    function wireImmersiveChrome() {
        let queued = false;
        let lastY = 0;
        document.addEventListener("pointermove", (event) => {
            lastY = event.clientY;
            if (queued || lastY >= 90) return;
            queued = true;
            window.requestAnimationFrame(() => {
                queued = false;
                document.dispatchEvent(new CustomEvent("tomato-reader:chrome-reveal"));
            });
        }, { passive: true });
    }

    /** Opens the page's own settings panel. The button is marked explicitly by
     *  each immersive page rather than guessed from the toolbar, because those
     *  toolbars carry unrelated buttons next to it. */
    function openPageSettings() {
        const button = document.querySelector("[data-pc-settings]");
        if (!button) return false;
        button.click();
        return true;
    }

    // ----------------------------------------------------------- shortcuts --

    function isTyping(target) {
        if (!target) return false;
        const tag = target.tagName;
        return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
    }

    function focusSearch() {
        const pageInput = document.getElementById("queryInput");
        if (pageInput) {
            pageInput.focus();
            pageInput.select();
            return;
        }
        window.location.href = route.search("");
    }

    function wireShortcuts() {
        document.addEventListener("keydown", (event) => {
            const ctrl = event.ctrlKey || event.metaKey;

            if (event.key === "F11") {
                event.preventDefault();
                const root = document.documentElement;
                if (document.fullscreenElement) document.exitFullscreen();
                else if (root.requestFullscreen) root.requestFullscreen();
                return;
            }
            if (event.altKey && event.key === "ArrowLeft") {
                event.preventDefault();
                window.history.back();
                return;
            }
            if (event.altKey && event.key === "ArrowRight") {
                event.preventDefault();
                window.history.forward();
                return;
            }
            if (event.key === "Escape" && isTyping(event.target)) {
                event.target.blur();
                return;
            }
            // Immersive pages hide their own bar; `S` reaches the controls that
            // live on it without hunting for them with the pointer.
            if (!ctrl && !event.altKey && !isTyping(event.target) &&
                (event.key === "s" || event.key === "S")) {
                if (openPageSettings()) event.preventDefault();
                return;
            }
            if (!ctrl) return;

            const key = event.key.toLowerCase();
            if (key === "k" || key === "f") {
                event.preventDefault();
                focusSearch();
            } else if (key === "l") {
                event.preventDefault();
                window.location.href = "/library.html";
            } else if (key === ",") {
                event.preventDefault();
                window.location.href = "/settings.html";
            } else if (key === "d" && !event.shiftKey) {
                event.preventDefault();
                applyTheme(currentTheme() === "dark" ? "light" : "dark");
                paintThemeButton();
            }
        });
    }

    /** Records the visit as soon as the page knows which work is open. */
    function autoTrack() {
        const params = new URLSearchParams(window.location.search);
        const id = params.get("book_id") || params.get("item_id");
        if (!id) return;
        const page = pageInfo();
        const defaultTab = page.key === "listen" ? "听书"
            : page.key === "comic" ? "漫画"
                : page.key === "video" ? "短剧"
                    : "小说";
        const tab = params.get("tab");
        shelf.touch({
            source: params.get("source") || "番茄",
            id: params.get("book_id") || id,
            // 听书是小说的一项功能，不再作为书架分类；播放URL里的 tab=听书
            // 仍保留给播放器路由使用，但书架归属统一记为小说。
            tab: tab === "听书" ? "小说" : (tab || defaultTab),
            chapter: params.get("item_id") || undefined,
        });
    }

    // ---------------------------------------------------------------- boot --

    function boot() {
        const info = pageInfo();
        document.body.classList.toggle("dark", currentTheme() === "dark");
        applyPrefs();
        mount(info);
        wireShortcuts();
        shelf.mergeListenTab();
        autoTrack();

        // A `?q=` deep link (the top bar search, or Ctrl+K from a reader) runs
        // the search page's own handler once it has wired its input.
        const query = new URLSearchParams(window.location.search).get("q");
        if (query && info.key === "search") {
            const start = () => {
                const input = document.getElementById("queryInput");
                if (!input) return false;
                input.value = query;
                const button = document.getElementById("searchBtn");
                if (button) button.click();
                return true;
            };
            let tries = 0;
            const tick = window.setInterval(() => {
                if (start() || ++tries > 40) window.clearInterval(tick);
            }, 100);
        }
    }

    window.TomatoReader = Object.freeze({
        version: VERSION,
        shelf,
        bindFavoriteButton,
        prefs,
        route,
        toast,
        /// Fetches a JSON API response, throwing on HTTP or business-code errors.
        async fetchJSON(url, options) {
            const response = await fetch(url, { cache: "no-store", ...(options || {}) });
            const text = await response.text();
            let payload;
            try { payload = JSON.parse(text); }
            catch { throw new Error("服务端返回了无法解析的数据"); }
            if (!response.ok || (payload.code !== undefined && payload.code !== 200 && payload.code !== 0)) {
                throw new Error(payload.message || "请求失败");
            }
            return payload;
        },
        track: (entry) => shelf.touch(entry),
        enrich: (entry) => shelf.enrich(entry),
        theme: currentTheme,
        setTheme: applyTheme,
    });

    if (document.readyState === "loading") {
        document.addEventListener("DOMContentLoaded", boot);
    } else {
        boot();
    }
})();
