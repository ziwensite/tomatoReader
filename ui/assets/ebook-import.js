// Local ebook import: parse TXT / Markdown / HTML / EPUB into the reader's
// chapter model: [{ title, content }]. No external libraries: EPUB is a ZIP,
// and we decode both STORED and DEFLATE entries using DecompressionStream,
// which WebView2 (Chromium) provides natively.
(function (root) {
    "use strict";

    const decoder = new TextDecoder("utf-8");

    function stripHtml(html) {
        const doc = new DOMParser().parseFromString(html, "text/html");
        doc.querySelectorAll("script,style,nav").forEach(n => n.remove());
        const blocks = [];
        doc.body.querySelectorAll("p,div,h1,h2,h3,h4,li,blockquote,br").forEach(node => {
            if (node.tagName === "BR") blocks.push("\n");
            else blocks.push(`\n${node.textContent}\n`);
        });
        const text = blocks.length ? blocks.join("") : doc.body.textContent;
        return text.split(/\n+/).map(s => s.replace(/\s+/g, " ").trim()).filter(Boolean).join("\n");
    }

    function splitLongText(text, title) {
        const paras = text.split(/\r?\n+/).map(s => s.trim()).filter(Boolean);
        return [{ title: title || "正文", content: paras.join("\n") }];
    }

    function parseMarkdown(text, title) {
        const chapters = [];
        let current = { title: title || "正文", lines: [] };
        for (const line of text.split(/\r?\n/)) {
            const heading = line.match(/^#{1,3}\s+(.+)$/);
            if (heading) {
                if (current.lines.length) chapters.push({ title: current.title, content: current.lines.join("\n") });
                current = { title: heading[1].trim(), lines: [] };
            } else if (line.trim()) {
                current.lines.push(line.trim());
            }
        }
        if (current.lines.length) chapters.push({ title: current.title, content: current.lines.join("\n") });
        return chapters.length ? chapters : splitLongText(text, title);
    }

    // ------------------------------------------------------------------ ZIP reader
    function dosDate(dos) {
        const year = ((dos >> 9) & 0x7F) + 1980;
        const month = (dos >> 5) & 0x0F;
        const day = dos & 0x1F;
        return new Date(year, month - 1, day);
    }

    async function inflateRaw(bytes, method) {
        if (method === 0) return bytes;
        if (method === 8 && root.DecompressionStream) {
            const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
            return new Uint8Array(await new Response(stream).arrayBuffer());
        }
        throw new Error("该 EPUB 使用了不支持的压缩方式");
    }

    async function readZip(buffer) {
        const view = new DataView(buffer);
        const bytes = new Uint8Array(buffer);
        // Find End of Central Directory signature.
        let eocd = -1;
        for (let i = bytes.length - 22; i >= Math.max(0, bytes.length - 65557); i -= 1) {
            if (view.getUint32(i, true) === 0x06054B50) { eocd = i; break; }
        }
        if (eocd < 0) throw new Error("不是有效的 EPUB/ZIP 文件");
        const count = view.getUint16(eocd + 10, true);
        let offset = view.getUint32(eocd + 16, true);
        const files = new Map();
        for (let n = 0; n < count; n += 1) {
            if (view.getUint32(offset, true) !== 0x02014B50) break;
            const method = view.getUint16(offset + 10, true);
            const compSize = view.getUint32(offset + 20, true);
            const nameLen = view.getUint16(offset + 28, true);
            const extraLen = view.getUint16(offset + 30, true);
            const commentLen = view.getUint16(offset + 32, true);
            const localOffset = view.getUint32(offset + 42, true);
            const name = decoder.decode(bytes.subarray(offset + 46, offset + 46 + nameLen));
            const localNameLen = view.getUint16(localOffset + 26, true);
            const localExtraLen = view.getUint16(localOffset + 28, true);
            const dataStart = localOffset + 30 + localNameLen + localExtraLen;
            const compressed = bytes.subarray(dataStart, dataStart + compSize);
            files.set(name, { method, data: compressed });
            offset += 46 + nameLen + extraLen + commentLen;
        }
        return files;
    }

    function resolvePath(base, href) {
        const url = new URL(href, `https://epub.local/${base}`);
        return decodeURIComponent(url.pathname.replace(/^\//, ""));
    }

    async function parseEpub(buffer) {
        const files = await readZip(buffer);
        const containerName = [...files.keys()].find(n => /META-INF\/container\.xml$/i.test(n));
        if (!containerName) throw new Error("EPUB 缺少 container.xml");
        const container = decoder.decode(await inflateRaw(files.get(containerName).data, files.get(containerName).method));
        const opfMatch = container.match(/full-path="([^"]+)"/);
        if (!opfMatch) throw new Error("EPUB 的 container.xml 无效");
        const opfPath = opfMatch[1];
        const opfEntry = files.get(opfPath);
        if (!opfEntry) throw new Error("EPUB 缺少 OPF 文件");
        const opf = decoder.decode(await inflateRaw(opfEntry.data, opfEntry.method));

        const titleMatch = opf.match(/<dc:title[^>]*>([\s\S]*?)<\/dc:title>/i);
        const bookTitle = titleMatch ? stripHtml(titleMatch[1]) : "本地电子书";

        // Build id -> href map from the manifest.
        const manifest = new Map();
        const manifestRe = /<item\b[^>]*\/>/gi;
        let m;
        while ((m = manifestRe.exec(opf))) {
            const id = (m[0].match(/id="([^"]+)"/) || [])[1];
            const href = (m[0].match(/href="([^"]+)"/) || [])[1];
            const type = (m[0].match(/media-type="([^"]+)"/) || [])[1] || "";
            if (id && href && /xhtml|html/i.test(type)) manifest.set(id, { href, type });
        }

        // Spine defines reading order.
        const spine = [];
        const spineBlock = (opf.match(/<spine\b[\s\S]*?<\/spine>/i) || [])[0] || "";
        const itemrefRe = /<itemref\b[^>]*idref="([^"]+)"/gi;
        while ((m = itemrefRe.exec(spineBlock))) {
            const item = manifest.get(m[1]);
            if (item) spine.push(item);
        }
        if (!spine.length) {
            for (const item of manifest.values()) spine.push(item);
        }

        const chapters = [];
        for (let i = 0; i < spine.length; i += 1) {
            const item = spine[i];
            const path = resolvePath(opfPath, item.href);
            const entry = files.get(path);
            if (!entry) continue;
            const xhtml = decoder.decode(await inflateRaw(entry.data, entry.method));
            const doc = new DOMParser().parseFromString(xhtml, "application/xhtml+xml");
            const titleEl = doc.querySelector("title, h1, h2, h3");
            const title = titleEl ? titleEl.textContent.trim() : `第 ${i + 1} 节`;
            const clone = doc.body ? doc.body.cloneNode(true) : doc.documentElement.cloneNode(true);
            clone.querySelectorAll("script,style").forEach(n => n.remove());
            chapters.push({ title, content: stripHtml(clone.innerHTML) });
        }

        if (!chapters.length) throw new Error("EPUB 中没有可读取的章节");
        return { title: bookTitle, chapters };
    }

    async function importFile(file) {
        const name = file.name || "";
        const lower = name.toLowerCase();
        if (/\.azw3$|\.azw$|\.mobi$/.test(lower)) {
            if (!root.TomatoReaderAZW3) throw new Error("AZW3 解析模块未加载");
            return await root.TomatoReaderAZW3.parseAzw3(file);
        }
        if (/\.epub$/.test(lower)) return await parseEpub(await file.arrayBuffer());
        const text = await file.text();
        const title = name.replace(/\.[^.]+$/, "");
        if (/\.md$|\.markdown$/.test(lower)) return { title, chapters: parseMarkdown(text, title) };
        if (/\.htm$|\.html$/.test(lower)) return { title, chapters: [{ title, content: stripHtml(text) }] };
        return { title, chapters: splitLongText(text, title) };
    }

    root.TomatoReaderBookImport = Object.freeze({ importFile });
})(window);
