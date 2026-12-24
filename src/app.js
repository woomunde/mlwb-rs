// MLWB M1 前端：Tauri 2 全局 API（withGlobalTauri）。
const invoke = window.__TAURI__ && window.__TAURI__.core
  ? window.__TAURI__.core.invoke.bind(window.__TAURI__.core)
  : null;

const $ = (id) => document.getElementById(id);
let currentThreadId = null;
let providersCache = [];

/* ---------- 基础 UI ---------- */
function toast(text) {
  let t = $("toast");
  if (!t) { t = document.createElement("div"); t.id = "toast"; document.body.appendChild(t); }
  t.textContent = text;
  t.classList.add("show");
  clearTimeout(t._timer);
  t._timer = setTimeout(() => t.classList.remove("show"), 2200);
}

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

// 轻量 markdown：```代码块 / `行内码` / **粗体**
function renderMd(s) {
  const blocks = [];
  let out = s.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, lang, code) => {
    blocks.push(`<pre><code>${escapeHtml(code.replace(/\n$/, ""))}</code></pre>`);
    return `\u0000${blocks.length - 1}\u0000`;
  });
  out = escapeHtml(out)
    .replace(/`([^`\n]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>");
  out = out.replace(/\u0000(\d+)\u0000/g, (_, i) => blocks[+i]);
  return out;
}

const ROBOT_SVG = `<svg viewBox="0 0 24 24" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="7" width="16" height="12" rx="3"/><path d="M12 4v3M8 4h8"/><circle cx="9" cy="13" r="1"/><circle cx="15" cy="13" r="1"/><path d="M9.5 16.5h5"/></svg>`;

function scrollBottom() {
  const chat = $("chat");
  chat.scrollTop = chat.scrollHeight;
}

function hideHero() { $("empty").style.display = "none"; }

function appendUser(text) {
  hideHero();
  const wrap = document.createElement("div");
  wrap.className = "msg-user";
  const b = document.createElement("div");
  b.className = "bubble";
  b.textContent = text;
  wrap.appendChild(b);
  $("msgs").appendChild(wrap);
  scrollBottom();
}

function appendAi(content, providerName, model, isErr) {
  hideHero();
  const wrap = document.createElement("div");
  wrap.className = "msg-ai" + (isErr ? " msg-err" : "");
  wrap.innerHTML =
    `<div class="ai-avatar">${ROBOT_SVG}</div>` +
    `<div class="ai-body">` +
    `<div class="ai-meta"><b>${escapeHtml(providerName || "AI")}</b>${model ? " · " + escapeHtml(model) : ""}</div>` +
    `<div class="ai-card">${isErr ? escapeHtml(content) : renderMd(content)}</div>` +
    `</div>`;
  $("msgs").appendChild(wrap);
  scrollBottom();
  return wrap;
}

function appendTyping(providerName) {
  return appendAi(`<span class="typing"><i></i><i></i><i></i></span>`, providerName, "", false);
}

/* ---------- 数据 ---------- */
async function loadProviders() {
  providersCache = await invoke("providers");
  const sel = $("provider");
  sel.innerHTML = "";
  for (const p of providersCache) {
    const opt = document.createElement("option");
    opt.value = p.id;
    opt.textContent = `${p.name} · ${p.region === "cn" ? "国内" : p.region === "local" ? "本地" : "国际"}`;
    sel.appendChild(opt);
  }
  sel.onchange = () => onProviderChange();
  onProviderChange();
  fillModelChips();
}

function currentProvider() {
  return providersCache.find((p) => p.id === $("provider").value);
}

function updateModelPlaceholder() {
  const p = currentProvider();
  if (p && p.default_models.length) $("model").placeholder = p.default_models[0];
}

// 切 provider 时联动：清旧 key、回填已存 key、刷新模型占位；本地模型无需 key
async function onProviderChange() {
  const p = $("provider").value;
  $("model").value = "";
  updateModelPlaceholder();
  const apikey = $("apikey");
  const prov = providersCache.find((x) => x.id === p);
  const isLocal = prov && prov.region === "local";
  apikey.value = "";
  apikey.placeholder = isLocal ? "本地模型无需 Key" : "sk-…（仅存本机 SQLite）";
  apikey.disabled = isLocal;
  if (isLocal) { $("btn-key").disabled = true; } else { $("btn-key").disabled = false; }
  if (!isLocal && p) {
    try { apikey.value = (await invoke("key_get", { provider: p })) || ""; } catch (_) {}
  }
}

// 把 hero 区模型标签填成可点击
async function fillModelChips() {
  const box = document.querySelector(".hero-tags");
  if (!box) return;
  // 收集所有 provider 的默认模型（去重）
  const seen = new Set();
  const chips = [];
  for (const p of providersCache) {
    for (const m of p.default_models) {
      if (seen.has(m)) continue;
      seen.add(m); chips.push({ model: m, providerId: p.id, providerName: p.name });
    }
  }
  // 最多显示 10 个，避免拥挤
  box.innerHTML = "";
  for (const c of chips.slice(0, 10)) {
    const b = document.createElement("button");
    b.className = "hero-chip";
    b.textContent = c.model;
    b.onclick = () => {
      $("provider").value = c.providerId;
      onProviderChange();
      $("model").value = c.model;
      toast(`已切换到 ${c.providerName} · ${c.model}`);
    };
    box.appendChild(b);
  }
}

async function refreshThreads() {
  const threads = await invoke("thread_list");
  const ul = $("threads");
  ul.innerHTML = "";
  for (const t of threads) {
    const li = document.createElement("li");
    li.textContent = t.title;
    li.dataset.id = t.id;
    if (t.id === currentThreadId) li.classList.add("active");

    // 重命名按钮
    const rename = document.createElement("span");
    rename.className = "rename";
    rename.title = "重命名";
    rename.textContent = "✎";
    rename.onclick = async (e) => {
      e.stopPropagation();
      const t2 = document.getElementById("threads").dataset;
      const newTitle = prompt("重命名线程：", t.title);
      if (!newTitle || newTitle === t.title) return;
      await invoke("thread_rename", { id: t.id, title: newTitle.trim() });
      refreshThreads();
    };
    li.appendChild(rename);

    const del = document.createElement("span");
    del.className = "del";
    del.textContent = "✕";
    del.title = "删除";
    del.onclick = async (e) => {
      e.stopPropagation();
      if (await needConfirm("delete")) {
        if (!confirm("【监督档】确认删除该线程及其全部消息？")) return;
      }
      await invoke("thread_delete", { id: t.id });
      if (t.id === currentThreadId) {
        currentThreadId = null; openFile = null; unsaved = false; updateFsCur();
        $("msgs").innerHTML = ""; $("empty").style.display = "";
      }
      refreshThreads();
    };
    li.appendChild(del);
    li.onclick = () => loadThread(t.id);
    ul.appendChild(li);
  }
  return threads;
}

async function loadThread(threadId) {
  currentThreadId = threadId;
  openFile = null; unsaved = false; updateFsCur();
  document.querySelectorAll("#threads li").forEach((li) =>
    li.classList.toggle("active", li.dataset.id === threadId));
  refreshGitPanel();
  refreshFileTree();
  const history = await invoke("history", { threadId });
  $("msgs").innerHTML = "";
  if (!history.length) { $("empty").style.display = ""; return; }
  hideHero();
  const pName = currentProvider()?.name || "AI";
  for (const m of history) {
    if (m.role === "user") appendUser(m.content);
    else appendAi(m.content, pName, "", false);
  }
}

/* ---------- 发送 ---------- */
function setBusy(busy) {
  $("btn-send").disabled = busy;
}

async function send() {
  const input = $("chat-input");
  const text = input.value.trim();
  if (!text || !invoke) return;
  input.value = "";
  input.style.height = "auto";

  // 没有线程就先建一个
  if (!currentThreadId) {
    const t = await invoke("thread_create", { title: text.slice(0, 20) || "新线程" });
    currentThreadId = t.id;
    await refreshThreads();
  }

  const provider = currentProvider();
  const providerId = provider?.id || "deepseek";
  const providerName = provider?.name || "AI";
  const model = $("model").value.trim() || undefined;

  appendUser(text);
  setBusy(true);
  const typingEl = appendTyping(providerName);

  try {
    const reply = await invoke("chat", { providerId, threadId: currentThreadId, model, userText: text });
    typingEl.remove();
    appendAi(reply, providerName, model || provider?.default_models?.[0] || "");
  } catch (e) {
    typingEl.remove();
    appendAi(String(e), providerName, "", true);
  } finally {
    setBusy(false);
    input.focus();
  }
}

/* ---------- 绑定 ---------- */
function bind() {
  $("btn-new").onclick = async () => {
    const title = $("new-thread").value.trim() || "未命名线程";
    const t = await invoke("thread_create", { title });
    $("new-thread").value = "";
    currentThreadId = t.id;
    $("msgs").innerHTML = "";
    await refreshThreads();
    loadThread(t.id);
  };
  $("new-thread").onkeydown = (e) => { if (e.key === "Enter" && !e.isComposing) $("btn-new").click(); };

  $("btn-key").onclick = async () => {
    const p = $("provider").value;
    if (!p || !$("apikey").value) { toast("请先选择 Provider 并填写 Key"); return; }
    await invoke("key_set", { provider: p, key: $("apikey").value });
    $("apikey").value = "";
    toast("Key 已保存（仅存本机 SQLite）");
  };

  $("btn-send").onclick = send;
  const input = $("chat-input");
  input.onkeydown = (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(); }
  };
  input.oninput = () => {
    input.style.height = "auto";
    input.style.height = Math.min(input.scrollHeight, 160) + "px";
  };

  /* ---------- M2 Git 面板 ---------- */
  $("btn-git-init").onclick = async () => {
    if (!currentThreadId) { toast("先选择或新建一个线程"); return; }
    try {
      const dir = await invoke("git_init_worktree", { threadId: currentThreadId, source: null });
      toast("worktree 已初始化：" + dir.split("/").pop());
      refreshGitPanel();
    } catch (e) { toast("初始化失败：" + e); }
  };
  $("btn-checkpoint").onclick = async () => {
    if (!currentThreadId) { toast("先选择线程"); return; }
    // 审批门：按当前档位判断是否需要人工确认
    if (await needConfirm("checkpoint")) {
      const ok = confirm("【监督档】确认执行 checkpoint（add -A + commit）？");
      if (!ok) return;
    }
    const msg = prompt("Checkpoint 提交信息：", "checkpoint: " + new Date().toLocaleString());
    if (!msg) return;
    try {
      const cp = await invoke("git_checkpoint", { threadId: currentThreadId, base: null, message: msg });
      toast("checkpoint 完成：" + cp.sha.slice(0, 8));
      refreshGitPanel();
    } catch (e) { toast("checkpoint 失败：" + e); }
  };
  $("btn-diff").onclick = openDiffPanel;
  $("diff-close").onclick = () => $("diff-panel").classList.remove("open");

  /* ---------- M2 审批档位 ---------- */
  loadApprovalLevel();
  $("approval-level").onchange = async () => {
    const lv = $("approval-level").value;
    try {
      await invoke("approval_set", { level: lv });
      approvalLevel = lv;
      toast("审批档位：" + label(lv));
    } catch (e) { toast("档位设置失败：" + e); }
  };
}

// 审批档位状态机（前端本地判断，对标 T3 Code 四档）
let approvalLevel = "supervise";
function label(lv) {
  return { supervise: "监督", auto_edit: "自动接受编辑", auto_policy: "自动策略", full: "高权限" }[lv] || lv;
}
// kind: edit|command|delete|checkpoint → 是否需人工确认
function needConfirm(kind) {
  switch (approvalLevel) {
    case "full": return false;
    case "auto_edit": return kind === "command" || kind === "delete";
    case "auto_policy": return kind === "command" || kind === "delete";
    case "supervise":
    default: return true;
  }
}
async function loadApprovalLevel() {
  try {
    approvalLevel = await invoke("approval_get") || "supervise";
    $("approval-level").value = approvalLevel;
  } catch (_) { $("approval-level").value = "supervise"; }
}

async function refreshGitPanel() {
  if (!currentThreadId) return;
  try {
    const st = await invoke("git_status", { threadId: currentThreadId, base: null });
    $("git-branch").textContent = st.branch + (st.changed_files ? " · " + st.changed_files + " 改动" : " · 干净");
    const dot = $("git-dot");
    dot.classList.remove("dirty", "clean");
    dot.classList.add(st.changed_files ? "dirty" : "clean");
  } catch (e) {
    $("git-branch").textContent = "未初始化";
    $("git-dot").className = "git-dot";
  }
}

function renderDiffText(txt) {
  return txt.split("\n").map((line) => {
    if (line.startsWith("+") && !line.startsWith("++")) return `<span class="add">${escapeHtml(line)}</span>`;
    if (line.startsWith("-") && !line.startsWith("--")) return `<span class="del">${escapeHtml(line)}</span>`;
    if (line.startsWith("@@")) return `<span class="hunk">${escapeHtml(line)}</span>`;
    if (line.startsWith("diff ") || line.startsWith("index ")) return `<span class="hunk">${escapeHtml(line)}</span>`;
    return escapeHtml(line);
  }).join("\n");
}

async function openDiffPanel() {
  if (!currentThreadId) { toast("先选择线程"); return; }
  try {
    const files = await invoke("git_diff", { threadId: currentThreadId, base: null });
    const ul = $("diff-files");
    ul.innerHTML = "";
    $("diff-view").innerHTML = "";
    if (!files.length) {
      ul.innerHTML = "<li style='color:var(--muted);cursor:default'>工作区干净，无改动</li>";
    }
    for (const f of files) {
      const li = document.createElement("li");
      li.innerHTML = `<span class="st">${escapeHtml(f.status)}</span> ${escapeHtml(f.path)}`;
      li.onclick = async () => {
        try {
          const txt = await invoke("git_diff_file", { threadId: currentThreadId, base: null, file: f.path });
          $("diff-view").innerHTML = renderDiffText(txt);
        } catch (e) {
          $("diff-view").innerHTML = "<span class='del'>" + escapeHtml(String(e)) + "</span>";
        }
      };
      ul.appendChild(li);
    }
    $("diff-panel").classList.add("open");
  } catch (e) {
    toast("读 diff 失败：" + e);
  }
}

// ============ M3 Monaco 编辑器 + 文件树 ============
let monacoReady = false;
let monacoInstance = null;
let monacoModel = null;
let openFile = null;      // 当前打开的文件相对路径
let unsaved = false;      // 有未保存修改

// 扩展名 → Monaco 语言（未命中走 plaintext 兜底）
function langForPath(p) {
  const ext = p.split(".").pop().toLowerCase();
  const map = {
    rs: "rust", py: "python", js: "javascript", jsx: "javascript", mjs: "javascript",
    ts: "typescript", tsx: "typescript", go: "go", c: "c", h: "c", cpp: "cpp", hpp: "cpp",
    cc: "cpp", cs: "csharp", java: "java", kt: "kotlin", rb: "ruby", php: "php",
    sh: "shell", bash: "shell", zsh: "shell", json: "json", jsonc: "json", json5: "json",
    html: "html", htm: "html", xml: "xml", svg: "xml", css: "css", scss: "scss",
    less: "less", md: "markdown", markdown: "markdown", sql: "sql", yml: "yaml",
    yaml: "yaml", toml: "ini", ini: "ini", lua: "lua", swift: "swift", dart: "dart",
    groovy: "groovy", scala: "scala", r: "r", pl: "perl", ex: "elixir", exs: "elixir",
    zig: "plaintext", nim: "plaintext", haskell: "plaintext", hs: "plaintext",
    vue: "html", svelte: "html", wasm: "plaintext", proto: "protobuf",
    dockerfile: "shell", makefile: "plaintext"
  };
  const base = p.split("/").pop().toLowerCase();
  if (base === "dockerfile" || base === "makefile") return map[base];
  return map[ext] || "plaintext";
}

function initMonaco() {
  if (monacoReady || typeof require === "undefined") return;
  try {
    require.config({ paths: { vs: "monaco/vs" } });
    require(["vs/editor/editor.main"], function () {
      monacoInstance = window.monaco;
      monacoInstance.editor.defineTheme("switcher-dark", {
        base: "vs-dark",
        inherit: true,
        rules: [
          { token: "comment", foreground: "5a6070" },
          { token: "keyword", foreground: "c586c0" },
          { token: "string", foreground: "98c379" },
          { token: "number", foreground: "d19a66" },
          { token: "type.identifier", foreground: "4ec9b0" }
        ],
        colors: {
          "editor.background": "#0d0f14",
          "editor.lineHighlightBackground": "#1a1d26",
          "editor.foreground": "#e8ebf2"
        }
      });
      monacoInstance.editor.create($("editor"), {
        theme: "switcher-dark",
        automaticLayout: true,
        minimap: { enabled: true },
        fontSize: 13,
        fontFamily: "Cascadia Code, Consolas, monospace",
        wordWrap: "on",
        scrollBeyondLastLine: false,
        renderLineHighlights: true
      });
      monacoInstance.editor.getModels().forEach((m) => m.dispose());
      monacoInstance.editor.setModel(null);
      monacoReady = true;
    });
  } catch (e) {
    console.warn("Monaco load fail:", e);
    toast("Monaco 加载失败：" + e);
  }
}

function newModel(text, lang) {
  const m = monacoInstance.editor.createModel(text, lang);
  if (monacoModel) monacoModel.dispose();
  monacoModel = m;
  monacoInstance.editor.setModel(m);
  monacoModel.onDidChangeContent(() => {
    unsaved = true;
    updateFsCur();
  });
}

async function openFileInEditor(rel) {
  if (!currentThreadId) { toast("先选择线程"); return; }
  if (!monacoReady) {
    initMonaco();
    await new Promise((r) => setTimeout(r, 400)); // 给 AMD 加载一点时间
    if (!monacoReady) { toast("编辑器尚未就绪，稍候再点"); return; }
  }
  try {
    const fc = await invoke("fs_read_file", { threadId: currentThreadId, path: rel });
    openFile = rel;
    newModel(fc.content, langForPath(rel));
    $("editor").focus();
    updateFsCur();
  } catch (e) {
    toast("打开文件失败：" + e);
  }
}

function updateFsCur() {
  const el = $("fs-cur");
  if (!openFile) { el.textContent = "未打开文件"; el.className = "fs-cur"; return; }
  el.textContent = openFile + (unsaved ? " · 未保存" : "");
  el.className = "fs-cur" + (unsaved ? " dirty" : "");
}

async function refreshFileTree() {
  if (!currentThreadId) return;
  const tree = $("file-tree");
  try {
    const nodes = await invoke("fs_tree", { threadId: currentThreadId });
    tree.innerHTML = "";
    if (!nodes.length) {
      tree.innerHTML = "<div class='tree-empty'>工作区为空<br/>点「新建文件」开始</div>";
      return;
    }
    for (const n of nodes) {
      if (n.is_dir) continue; // 文件树只列文件，目录靠 path 里的 / 缩进
      const div = document.createElement("div");
      div.className = "tree-item" + (openFile === n.path ? " active" : "");
      const depth = n.path.split("/").length;
      div.style.paddingLeft = 10 + (depth - 1) * 14 + "px";
      div.innerHTML =
        `<span class="tree-ic">${fileIcon(n.name)}</span>` +
        `<span class="tree-name">${escapeHtml(n.name)}</span>` +
        `<span class="tree-path">${escapeHtml(n.path.split("/").slice(0, -1).join("/"))}</span>`;
      div.onclick = () => openFileInEditor(n.path);
      tree.appendChild(div);
    }
  } catch (e) {
    tree.innerHTML = `<div class="tree-empty">未初始化 worktree<br/>${escapeHtml(String(e))}</div>`;
  }
}

function fileIcon(name) {
  const ext = name.split(".").pop().toLowerCase();
  const m = {
    rs: "🦀", py: "🐍", js: "🟨", jsx: "⚛️", ts: "🟦", tsx: "⚛️",
    go: "🐹", c: "🟦", cpp: "🟦", h: "🟦", java: "☕", kt: "☕",
    html: "🌐", css: "🎨", json: "📋", md: "📝", sql: "🗄", sh: "⚙️",
    toml: "⚙️", yaml: "⚙️"
  };
  return m[ext] || "·";
}

/* ---------- M3 代码视图绑定 ---------- */
function bindCodeView() {
  $("tab-chat").onclick = () => showView("chat");
  $("tab-code").onclick = () => showView("code");
  function showView(v) {
    $("tab-chat").classList.toggle("active", v === "chat");
    $("tab-code").classList.toggle("active", v === "code");
    $("chat-view").classList.toggle("hidden", v !== "chat");
    $("code-view").classList.toggle("hidden", v !== "code");
    if (v === "code") {
      initMonaco();
      refreshFileTree();
      setTimeout(() => monacoInstance && monacoInstance.editor.get(), 100);
    }
  }

  $("btn-new-file").onclick = async () => {
    if (!currentThreadId) { toast("先选择线程"); return; }
    const p = prompt("新文件路径（相对 worktree 根）：", "src/main.rs");
    if (!p) return;
    try {
      await invoke("fs_create_file", { threadId: currentThreadId, path: p });
      await refreshFileTree();
      openFileInEditor(p);
      toast("已创建：" + p);
    } catch (e) { toast("创建失败：" + e); }
  };

  $("btn-save-file").onclick = async () => {
    if (!currentThreadId || !openFile || !monacoModel) { toast("没有可保存的文件"); return; }
    // 审批门：文件编辑按档位判断
    if (await needConfirm("edit")) {
      const ok = confirm(`【监督档】保存 ${openFile}？\n（当前档位：${label(approvalLevel)}）`);
      if (!ok) return;
    }
    try {
      await invoke("fs_write_file", { threadId: currentThreadId, path: openFile, content: monacoModel.getValue() });
      unsaved = false;
      updateFsCur();
      await refreshFileTree();
      toast("已保存：" + openFile);
    } catch (e) { toast("保存失败：" + e); }
  };

  $("btn-del-file").onclick = async () => {
    if (!currentThreadId || !openFile) { toast("没有可删除的文件"); return; }
    if (await needConfirm("delete")) {
      if (!confirm(`【监督档】删除 ${openFile}？`)) return;
    }
    try {
      await invoke("fs_delete", { threadId: currentThreadId, path: openFile });
      openFile = null;
      unsaved = false;
      updateFsCur();
      await refreshFileTree();
      toast("已删除");
    } catch (e) { toast("删除失败：" + e); }
  };

  // Ctrl+S 保存
  window.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "s" && !$("code-view").classList.contains("hidden")) {
      e.preventDefault();
      $("btn-save-file").click();
    }
  });
}

// ============ M4 Agent 驱动面板 ============
let agentDriver = "llm"; // llm | cli
let cliPresets = [];
let cliPresetId = "claude";
let agentStreamEl = null; // 当前流式输出消息块
let agentStreamLines = [];

function bindAgentPanel() {
  $("agent-driver").onchange = () => {
    agentDriver = $("agent-driver").value;
    $("cli-preset-box").classList.toggle("show", agentDriver === "cli");
    if (agentDriver === "cli" && !cliPresets.length) loadCliPresets();
  };
  $("cli-preset").onchange = () => { cliPresetId = $("cli-preset").value; };
  $("btn-agent-send").onclick = runAgent;
}

async function loadCliPresets() {
  try {
    cliPresets = await invoke("agent_cli_presets");
    const sel = $("cli-preset");
    sel.innerHTML = "";
    for (const p of cliPresets) {
      const opt = document.createElement("option");
      opt.value = p.id;
      opt.textContent = p.name + (p.available ? "" : "（未安装）");
      if (!p.available && p.id !== "custom_cli") opt.disabled = true;
      sel.appendChild(opt);
    }
    // 默认选第一个可用的
    cliPresetId = cliPresets.find(p => p.available)?.id || "custom_cli";
    sel.value = cliPresetId;
  } catch (e) {
    toast("加载 CLI 预设失败：" + e);
  }
}

async function runAgent() {
  if (!currentThreadId) { toast("先选择或新建一个线程"); return; }
  const input = $("chat-input");
  const prompt = input.value.trim();
  if (!prompt) { toast("先输入 Agent 要执行的任务"); return; }
  input.value = "";

  // 审批门：CLI 命令走 needConfirm("command")
  if (agentDriver === "cli" && await needConfirm("command")) {
    const preset = cliPresets.find(p => p.id === cliPresetId);
    const cmdStr = preset ? `${preset.command} ${preset.args.join(" ")}` : cliPresetId;
    if (!confirm(`【监督档】执行 CLI Agent：\n${cmdStr} <<< "${prompt.slice(0, 80)}…"`)) return;
  }

  appendUser(prompt + (agentDriver === "cli" ? `（CLI: ${cliPresetId}）` : ""));
  setBusy(true);

  // 流式消息块
  agentStreamEl = document.createElement("div");
  agentStreamEl.className = "msg-ai msg-cli";
  agentStreamEl.innerHTML =
    `<div class="ai-avatar">${ROBOT_SVG}</div>` +
    `<div class="ai-body">` +
    `<div class="ai-meta"><b>${agentDriver === "cli" ? "CLI Agent" : "Agent"}</b> · ${escapeHtml(agentDriver === "cli" ? cliPresetId : currentProvider()?.name || "LLM")}</div>` +
    `<div class="cli-tag">streaming</div>` +
    `<div class="cli-stream"></div>` +
    `</div>`;
  const streamBox = agentStreamEl.querySelector(".cli-stream");
  agentStreamEl.querySelector(".ai-meta").style.display = "";
  $("msgs").appendChild(agentStreamEl);
  scrollBottom();

  if (agentDriver === "cli") {
    // CLI 流式：监听 agent-stream 事件
    const listener = (evt) => {
      const payload = evt.payload || {};
      if (payload.threadId !== currentThreadId) return;
      streamBox.textContent += payload.line + "\n";
      streamBox.scrollTop = streamBox.scrollHeight;
      scrollBottom();
    };
    const doneListener = (evt) => {
      const payload = evt.payload || {};
      if (payload.threadId !== currentThreadId) return;
      agentStreamEl.querySelector(".cli-tag").textContent = "done · exit " + payload.exitCode;
      cleanup();
    };
    const cleanup = () => {
      if (window.__TAURI__ && window.__TAURI__.event) {
        window.__TAURI__.event.listen("agent-stream", listener).then(d => d.unlisten());
      }
      setBusy(false);
      input.focus();
      agentStreamEl = null;
    };
    try {
      await invoke("agent_cli_run_stream", {
        threadId: currentThreadId,
        presetId: cliPresetId,
        prompt: prompt,
      });
      // 命令返回 = 流结束，触发 done
      const doneTag = agentStreamEl?.querySelector(".cli-tag");
      if (doneTag) doneTag.textContent = "done";
      cleanup();
    } catch (e) {
      const errTag = agentStreamEl?.querySelector(".cli-tag");
      if (errTag) errTag.textContent = "error";
      streamBox.textContent += "\n[error] " + e + "\n";
      cleanup();
    }
  } else {
    // 内建 LLM（原 chat 命令）
    try {
      const providerId = currentProvider()?.id || "deepseek";
      const reply = await invoke("chat", { providerId, threadId: currentThreadId, userText: prompt });
      agentStreamEl.remove();
      appendAi(reply, currentProvider()?.name || "AI", "", false);
    } catch (e) {
      agentStreamEl.remove();
      appendAi(String(e), currentProvider()?.name || "AI", "", true);
    }
    setBusy(false);
    input.focus();
    agentStreamEl = null;
  }
}

(async () => {
  bind();
  bindCodeView();
  bindAgentPanel();
  if (!invoke) { toast("Tauri API 未加载"); return; }
  try {
    await loadProviders();
    await refreshThreads();
  } catch (e) {
    console.warn("init:", e);
    toast("初始化失败：" + e);
  }
})();
