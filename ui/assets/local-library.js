// Persistent local ebook library backed by IndexedDB. Unlike localStorage
// (~5 MB ceiling), IndexedDB comfortably holds whole books, so imports of large
// TXT/EPUB files no longer fail. All methods are async and return Promises.
(function (root) {
    "use strict";

    const DB_NAME = "tomato-reader-local-library";
    const DB_VERSION = 1;
    const STORE = "books";

    function openDB() {
        return new Promise((resolve, reject) => {
            if (!root.indexedDB) {
                reject(new Error("当前环境不支持 IndexedDB"));
                return;
            }
            const req = root.indexedDB.open(DB_NAME, DB_VERSION);
            req.onupgradeneeded = () => {
                const db = req.result;
                if (!db.objectStoreNames.contains(STORE)) {
                    db.createObjectStore(STORE, { keyPath: "id" });
                }
            };
            req.onsuccess = () => resolve(req.result);
            req.onerror = () => reject(req.error || new Error("打开本地书架失败"));
        });
    }

    function request(req) {
        return new Promise((resolve, reject) => {
            req.onsuccess = () => resolve(req.result);
            req.onerror = () => reject(req.error || new Error("本地书架读取失败"));
        });
    }

    async function list() {
        const db = await openDB();
        const transaction = db.transaction(STORE, "readonly");
        const records = await request(transaction.objectStore(STORE).getAll());
        const items = records
            .map((rec) => ({
                id: rec.id,
                title: rec.title || "本地电子书",
                cover: rec.cover || "",
                chapters: rec.chapters ? rec.chapters.length : 0,
                at: rec.at || 0,
            }))
            .sort((a, b) => b.at - a.at);
        return items;
    }

    async function save(book) {
        if (!book || !Array.isArray(book.chapters) || !book.chapters.length) {
            throw new Error("文件中没有可读取的章节");
        }
        const id = `local-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
        const record = {
            id,
            title: book.title || "本地电子书",
            cover: book.cover || "",
            chapters: book.chapters,
            at: Date.now(),
        };
        const db = await openDB();
        const transaction = db.transaction(STORE, "readwrite");
        await request(transaction.objectStore(STORE).put(record));
        return id;
    }

    async function get(id) {
        if (!id) return null;
        try {
            const db = await openDB();
            const transaction = db.transaction(STORE, "readonly");
            const record = await request(transaction.objectStore(STORE).get(id));
            if (!record || !Array.isArray(record.chapters)) return null;
            return record;
        } catch (_) {
            return null;
        }
    }

    async function remove(id) {
        const db = await openDB();
        const transaction = db.transaction(STORE, "readwrite");
        await request(transaction.objectStore(STORE).delete(id));
    }

    root.TomatoReaderLocalLibrary = Object.freeze({ list, save, get, remove });
})(window);
