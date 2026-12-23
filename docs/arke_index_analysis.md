# Arke 快速索引查询与排除指定文件夹方案完整分析

> 分析对象：`https://github.com/Koimsurai/Arke`（commit `a272bf9`，v0.14.2，2026-12-22）
> 核心模块：`crates/core/src/index*`、`crates/core/src/index_service/*`、`crates/indexd/*`、`crates/app/src/global_search.rs`、`crates/app/src/workspace/settings_panel/{search_page,exclude_box}.rs`

---

## 0. 总览：为什么快

Arke 的「本机全局搜索」（This PC）对标 Everything，但**不需要管理员权限、不捆绑第三方程序**。它的思路是：

| 环节 | 做法 | 关键点 |
| --- | --- | --- |
| 建索引 | 普通目录遍历（`Fs::read_dir` 一次拿名字/大小/mtime/属性，不打开文件）；可选 `arke-indexd` 管理员服务直读 NTFS `$MFT` 与 USN 日志 | 1.3M 项 ReFS 盘从零建索引 10.2 s（Everything 1.4.1 为 118 s）；C:\ 搜 `mintty` 3.4 s |
| 存储 | 列式 + 字符串池：每节点 8 字节，每个不同文件名只存一次，带 32-bit 字符掩码与拼音拼写；文件直接 `mmap` 映射，无拷贝 | 按名字去重，开发者磁盘可省一半以上 |
| 查询 | 第一遍扫**不同名字**（去重后）+ nucleo 模糊匹配；多线程按 16K 块扫节点，每线程维护 Top-K 小顶堆；只对赢家拼完整路径 | 12K 项/次块调度，快核自然多做；单次查询可取消 |
| 增量 | 主索引 + `Delta`（自带一套同结构小索引）+ 位图 `gone`；USN/fanotify 或 watcher 跟进；定期 merge 生成新文件 | 修改不重建索引；merge 占时 ≤1% |
| 排除 | 统一 `BuildRules::skips_folder`，贯穿建索引、合并、运行期变更记录、规则对齐；**排除文件夹本身仍可搜到，只不索引其内容** | 改排除列表不需重建；`align` 原地生效 |

核心代码入口在 `crates/core/src/index.rs` 模块头注释，原文已把设计讲得很清楚：

```rust
//! Global search index ("This PC"): like Everything, but **without admin rights and without
//! bundling third-party programs**.
//! - **Build**: several background threads walk directories (`Fs::read_dir` returns name, size,
//!   mtime and attributes without opening files). Symlinks and junctions are not followed
//!   (cycles), and a few system folders are skipped. A hard disk is walked by one thread of its
//!   own, depth first ([`RootDrive`]).
//! - **Storage**: each node holds its parent with the flags in its top bits and a name offset in
//!   a string pool (8 bytes); size and mtime live in separate columns (8 bytes; the few sizes
//!   of 4 GiB and more in a small table of their own). The pool is one big string holding each
//!   distinct name once, with its char mask and length, and for a name with Han characters its
//!   pinyin spellings (#217, `crate::pinyin`), so `bg` finds 报告.docx without spelling names
//!   on every keystroke.
//! - **Query** (syntax in [`crate::index_query`]): a first pass goes over the distinct names
//!   (a name shared by many items is matched once), rejecting impossible ones with the char
//!   mask (a single AND) and handing the rest to nucleo. Then threads take small chunks of
//!   items (faster cores do more), apply filters and look each name up in the first pass;
//!   per-thread top results are merged. Full paths are built only for the winners. Can search
//!   only within the previous matches (narrowing while typing; item by item, no first pass).
//! - **Updates**: changes after the build go into a [`Delta`], an index of their own over this
//!   one that the same scan searches; a merge folds it into a new index.
```

---

## 1. 快速索引查询功能

### 1.1 架构分层

```
crates/app/src/global_search.rs         开关、设置、root 发现、网络盘、派发查询
        │
        ▼
crates/core/src/index_service/set.rs    IndexSet：每盘一个 IndexService，并行查询后 best(hits, limit)
        │
        ▼
crates/core/src/index_service/search.rs IndexService::search_until：Query 解析、narrow 缓存、主索引+Delta
        │
        ▼
crates/core/src/index/search.rs         Index::search_with：两遍扫描 + 排名 + 路径/高亮
        │
        ├── crates/core/src/index_query.rs   Query / NameMatch / BestBy / 过滤器解析（纯计算）
        ├── crates/core/src/index/storage.rs 列式 Column / Names / 字符串池条目 / 拼音
        ├── crates/core/src/index/persist.rs ARKEIDX9 mmap 文件读写、readahead
        ├── crates/core/src/index/delta.rs   增量索引 Delta、merge_hits
        └── crates/core/src/index/tree.rs    Children（父子表）、items_under（按目录取子树）
```

### 1.2 数据结构：8 字节节点 + 名字池

`crates/core/src/index.rs`：

```rust
const NO_PARENT: u32 = u32::MAX;
const PARENT_BITS: u32 = 28;
const PARENT_MASK: u32 = (1 << PARENT_BITS) - 1; // 约 2.68 亿条上限
const FLAG_DIR: u8 = 1;
const FLAG_HIDDEN: u8 = 2;
const FLAG_LINK: u8 = 4;       // symlink / junction / mount point
const FLAG_PRUNED: u8 = 8;     // 内容不在索引里的真实目录
const FLAG_CLOUD: u8 = FLAG_PRUNED; // 文件上的云占位符，复用同一位
const _: () = assert!(size_of::<Node>() == 8 && align_of::<Node>() == 4);

#[repr(C)]
struct Node {
    /// 低 28 位是父 id（PARENT_MASK 表示根），高 4 位是 flags
    up: u32,
    /// 名字池里的字节偏移（4 的倍数），相同名字共用
    name: u32,
}
impl Node {
    fn new(parent: u32, name: u32, flags: u8) -> Self {
        let parent = if parent == NO_PARENT { PARENT_MASK } else { parent & PARENT_MASK };
        Self { up: parent | (u32::from(flags) << PARENT_BITS), name }
    }
    const fn parent(self) -> u32 {
        match self.up & PARENT_MASK { PARENT_MASK => NO_PARENT, p => p }
    }
    const fn flags(self) -> u8 { (self.up >> PARENT_BITS) as u8 }
}
```

`Index` 的列布局（全部 `Column<T>`，构建时在堆上，打开后 `mmap` 映射）：

```rust
pub struct Index {
    roots: Vec<PathBuf>,
    nodes: Column<Node>,       // 8 B / 项
    sizes: Column<u32>,        // 4 B / 项；>=4GiB-1 的左 SIZE_BIG 哨兵
    big_ids: Column<u32>,      // 大文件 id 表（升序）
    big_sizes: Column<u64>,
    mtimes: Column<u32>,       // Unix 秒
    attrs: Column<u8>,         // R/H/S/A 四个属性位
    skipped_ids: Column<u32>,  // 规则跳过的目录 id（全卷 listing 已带其内容，保留统计）
    skipped: Column<u64>,      // 每目录 SKIPPED_WORDS = 4 + 类别数 个 u64
    names: Names,              // 去重字符串池
    name_marks: Column<u32>,   // 每 4096 个不同名字一个池偏移，第一遍扫描的分片点
    name_count: usize,
    built_at: u64,
    cursors: Vec<Option<Cursor>>,
    skipped_build_dirs: bool,
    excluded_hash: u32,        // 排除列表指纹；变化则缓存失效
    dedup: Option<hashbrown::HashTable<u32>>, // 仅构建期，FNV-1a 去重
    children: Option<Children>, // 安装后构造的父子索引，不落盘
    since: gone::Since,        // 运行期删除位图 + 规则变更
    extensions: Vec<(u32, Vec<u8>)>,
    base: Option<(Arc<Self>, u32)>, // 仅 Delta：主索引与长度
}
```

**名字池条目**（`crates/core/src/index/storage.rs`）：4 字节对齐，每字节尽量 ASCII 以保持整个池是合法 UTF-8：

```
[mask: 5×7bit ASCII] [len_prefix: 1B 或 3B] [name UTF-8] [padding 到 4 对齐]
  └ 若最后 1 字节含 SPELLED(0x10) 标志，则 name 后追加：
    [count: 1B] [spellings 合掩码: 5×7bit] [len_prefix + spelling] × count
```

- `char_mask(name)`：a-z（忽略大小写）各 1 位，数字共 1 位，`.` `_` `-` 空格各 1 位，非 ASCII 共 1 位（`MASK_NON_ASCII = 1<<27`），共 32 位。
- `Needle::new(name_part)` 取出查询必须包含的字符位；`may_match(mask)` 只需一次按位 AND：`mask & MASK_NON_ASCII != 0` 直接放行（因 nucleo 会折叠 é→e 等），否则要求 `(mask & need) == need`。**这是纯拒绝过滤，绝不误杀真实匹配**。
- 含汉字的名字预先算好全拼与首字母（`crate::pinyin::spellings`）及拼音掩码，所以 `bg` 可以直接命中 `报告.docx`，无需每次按键现场拼字。
- `NameMatches` 用「每 4 字节池槽 1 bit」的位图 + `before` 前缀和，让第二遍扫描以 O(1) 查到某名字在第一遍里的得分。

**文件持久化**（`persist.rs`，magic `ARKEIDX9`，兼容读 `ARKEIDX8`）：header + 各连续 8 对齐列 + 扩展区；`Index::open` 校验后 `mmap`，零拷贝；Windows 上 `Readahead::run` 用 `PrefetchVirtualMemory` 预读（不超过空闲物理内存 1/4）。

### 1.3 查询语法解析（`crates/core/src/index_query.rs`）

`Query::parse` 是纯计算，不碰文件系统：按引号外空白切 token，依次尝试 `apply_filter`，不认识的 token 归入 `text`。

| 语法 | 解析结果 |
| --- | --- |
| `report` | `text`，按 `NameMatch` 匹配（默认 `Any`：先列精确，再列模糊 `Similar`） |
| `'report` | 精确匹配，不列相似项 |
| `docs\report` | `split_query` 按最后一个 `\`/`/` 拆成 `dir_part=docs` + `name_part=report` |
| `ext:pdf;docx` / `*.pdf` | `ext: Vec<String>`（小写无点） |
| `size:>10mb` / `1mb..10mb` / `size:large` | `size: Option<(u64,u64)>`，并隐含 `kind=File` |
| `dm:today` / `dm:7d` / `dm:2026-11` | `modified: Option<(i64,i64)>`（本地时区） |
| `file:` / `folder:` / `type:image;video` | `kind` / `types` |
| `*.*`, `report*`, `a*b`, `??.txt` | `globs: Vec<Wildcard>` |
| `content:"due date"` | 内容搜索（仅当前目录及子目录，索引扫描中忽略） |
| `!` `^` `$` | nucleo 排除 / 前缀 / 后缀 |

过滤器快速判定 `Query::accepts(name, is_dir, size, modified)`：先查 `kind`，再 `globs`、`ext`、`size`、`modified`、`types`，目录不接受 `content:`。

`Query::text` 与 `NameMatch` / `BestBy` 分离：芯片（chips）与文本框共用同一个 `Query` 模型。`BestBy` 决定超过 `limit` 时按什么挑（匹配度 / 最新 / 最旧 / 最大 / 最小），避免「先挑最佳匹配再按日期排」漏掉新文件。

### 1.4 查询执行主流程：两遍扫描

**第一遍：不同名字去重匹配**（`Index::match_names`）

- 先由 `first_pass_pays(name_part, needle)` 判断是否值得：查询若全是 ≤2 字符的短词（`a`、`re`），字符掩码放行率过高，去重匹配省下的子串匹配很便宜，反而抵不过「每节点查表 + 单线程归集」的开销，此时跳到「逐节点」路径。判断用 4096 个抽样名字（`mask_share`），放行占比 > 8/16 就放弃第一遍。
- 值得时按 `name_marks` 把池切成每 4096 个名字一片，由常驻 `rayon_core::ThreadPool`（`index-scan-N`，首次查询创建，避免每次按键建线程）并行处理；每片写 `seen: Vec<AtomicU64>`（每 4 字节池槽 1 bit，按 64 bit 字 OR 合并），并收集 `NameHit { score, len, excluded }`。
- `entry_score` 先用 `Needle` 掩码筛，再用 nucleo `Pattern::score` 给原名打分；不中或名字含汉字则再试拼音拼写 `pinyin::best_spelled`（得分更低）。
- 结果 `NameMatches::new` 由 `bits` + `before` + `hits` 构成，`get(at)` O(1) 查名字对应命中。

**第二遍：节点扫描**（`Index::scan_nodes` / `Index::scan`）

- `CHUNK = 16 * 1024`，`next: AtomicUsize` 动态取下一块；快核自然领更多块，不等最慢线程。每线程 `WORK` thread_local 持有 `Matcher`、字符缓冲 `buf` 和 `BinaryHeap<Reverse<Rank>>`（自己的 Top-K，大小 `keep`）。
- 每个节点依次判定：
  1. `is_gone(id)`（运行期位图，1 bit/项，无变化时不查）；
  2. `!show_hidden && FLAG_HIDDEN`；
  3. 有第一遍结果：直接 `first.get(node.name)` 拿 `(score, len, excluded)`，命中才检查 `Query::accepts`；
  4. 无第一遍结果：取 `PoolEntry`，字符掩码筛 → `Query::accepts` → `entry_score`（逐节点模式）；
  5. `collect_matched` 时记录所有模糊命中 id（供下次输入收窄）；
  6. `excluded`（精确命中需要从相似结果中剔除）则跳过；
  7. `BestBy` 覆盖打分；构造 `Rank(score, u16::MAX - name_len, u32::MAX - id)`，同分偏好短名、再偏好遍历序（浅目录），结果与线程切分无关。
- 收尾合并各线程 `Chunk.top`，排序后进入 `finish`：只对 **≤ limit 的赢家**拼完整路径、查 `dir_part` 的父目录匹配（按 parent 缓存 `dir_ok`）、排除精确匹配、算高亮字节区间 `pinyin::name_indices` + `char_ranges_to_bytes`、填 `IndexHit { path, is_dir, size, modified, highlights, score, cloud, attrs }`。

**核心代码**（`crates/core/src/index/search.rs` 精简合并，行号 121–200、212–360）：

```rust
const CHUNK: usize = 16 * 1024;
const SHORT_TERM: usize = 2;
const SAMPLE_NAMES: usize = 4096;
const BROAD_SHARE: usize = 8;
const BROAD_OF: usize = 16;

pub fn search_with(&self, s: &Search, delta: Option<&Delta>) -> SearchResult {
    let query = s.query;
    if query.is_empty() || self.nodes.is_empty() { return empty; }
    let (dir_part, name_part) = split_query(query.text.trim());
    let pattern = (!name_part.is_empty()).then(|| name_pattern(name_part, query.names));
    let exact = ExactMatch::of(dir_part, name_part, query.names);
    let keep = if dir_part.is_some() { s.limit * 20 } else { s.limit };
    let total = s.within.map_or(self.nodes.len(), <[u32]>::len);
    let threads = s.threads.max(1).min(total.div_ceil(CHUNK).max(1));
    let matching = Matching {
        pattern: pattern.as_ref(),
        exclude: exact.as_ref().filter(|e| e.dir.is_none()).map(|e| &e.name),
        needle: (!name_part.is_empty()).then(|| Needle::new(name_part)),
        keep, names: None,
    };
    // 第一遍：全量查询 + 值得 + 有名字模式，才扫不同名字
    let first = match (matching.pattern, s.within) {
        (Some(_), None) if self.first_pass_pays(name_part, matching.needle) =>
            self.match_names(&matching, s.threads.max(1), &cancelled),
        _ => None,
    };
    let matching = Matching { names: first.as_ref(), ..matching };
    let results = self.scan_nodes(s, &matching, total, threads, &cancelled);
    // 合并各线程 Top-K 与 matched ids
    let mut candidates = Vec::new();
    for chunk in results { candidates.extend(chunk.top); }
    candidates.sort_unstable_by(|a, b| b.cmp(a));
    let hits = self.finish(candidates, pattern.as_ref(),
        dir_part.map(|d| (d, query.names)), exact.as_ref().filter(|e| e.dir.is_some()),
        s.limit, delta.filter(|d| d.has_moves()));
    SearchResult { hits, matched, cancelled: false }
}

pub(super) fn first_pass_pays(&self, name_part: &str, needle: Option<Needle>) -> bool {
    let short = name_part.split_whitespace().all(|term| {
        term.trim_start_matches(['!', '^', '\'']).trim_end_matches('$').chars().count() <= SHORT_TERM
    });
    let Some(needle) = needle.filter(|_| short) else { return true; };
    let (passed, sampled) = self.mask_share(needle); // 抽样 4096 个名字
    passed * BROAD_OF < sampled * BROAD_SHARE
}

fn scan_nodes(&self, s: &Search, m: &Matching, total: usize, threads: usize,
              cancelled: &(dyn Fn() -> bool + Sync)) -> Vec<Chunk> {
    let next = AtomicUsize::new(0);
    let worker = || {
        WORK.with_borrow_mut(|slot| {
            let work = slot.get_or_insert_with(Work::new);
            let mut out = Chunk::default();
            loop {
                let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                if start >= total || cancelled() { break; }
                self.scan(s, start..(start + CHUNK).min(total), m, work, &mut out);
            }
            out.top = work.top.drain().map(|Reverse(x)| x).collect();
            out
        })
    };
    // 常驻 rayon 线程池 scope 并行；无池则单线程
    ...
}

fn scan(&self, s: &Search, range: Range<usize>, m: &Matching, work: &mut Work, out: &mut Chunk) {
    let (nodes, mtimes, sizes) = (&*self.nodes, &*self.mtimes, self.sizes());
    let names: &str = &self.names;
    let gone = self.any_gone();
    for k in range {
        let id = match s.within { Some(w) => w[k], None => k as u32 };
        let Some(node) = nodes.get(id as usize) else { continue };
        if gone && self.is_gone(id) { continue; }
        if !s.show_hidden && node.flags() & FLAG_HIDDEN != 0 { continue; }
        let mtime = mtimes[id as usize];
        let is_dir = node.flags() & FLAG_DIR != 0;
        let accepts = |name: &str| !s.query.has_filters()
            || s.query.accepts(name, is_dir, sizes.get(id as usize), i64::from(mtime));
        let (score, len, excluded) = if let Some(first) = m.names {
            let Some(hit) = first.get(node.name) else { continue };
            if s.query.has_filters() && !accepts(name_entry(names, node.name).unwrap_or("")) { continue }
            (hit.score, hit.len, hit.excluded)
        } else {
            let Some(entry) = node_entry(names, node.name) else { continue };
            if m.needle.is_some_and(|n| !n.may_match(entry.mask) && !entry.spelled.may_match(Some(n)))
                || !accepts(entry.name) { continue }
            let score = match m.pattern {
                Some(p) => entry_score(m.needle, p, &entry, work)?,
                None => mtime, // 仅过滤器：按最新排序
            };
            (score, entry.name.len() as u16, m.exclude.is_some_and(|e| entry_score(...).is_some()))
        };
        if s.collect_matched { out.ids.push(id); }
        if excluded { continue; }
        let score = match s.query.best {
            BestBy::Match => score,
            best => best.place(mtime, sizes.get(id as usize)).unwrap_or(score),
        };
        let rank = Rank::new(score, len, id);
        if work.top.len() >= m.keep {
            match work.top.peek() { Some(Reverse(last)) if rank > *last => { work.top.pop(); }, _ => continue }
        }
        work.top.push(Reverse(rank));
    }
}

#[derive(Clone, Copy, PartialOrd, Ord)]
struct Rank(u32, u16, u32); // (score, MAX-name_len, MAX-id)
```

### 1.5 逐键收窄（Narrowing）与 Delta 合并

`crates/core/src/index_service/search.rs`：

- `can_narrow(input)`：非空且不含 `! ^ $ ' \ / : * ? |` 等特殊语法；`can_store(input)` 额外要求每个 ASCII 词 ≥3 字符（1–2 字符按子串匹配，扩成 3 字符后变成模糊匹配，可能引入旧结果没有的新命中，故不能收窄；也避免短词存下数百万 id）。
- `refines(prev, next)`：仅 `next` 以 `prev` 为前缀，且同一索引、同 `show_hidden`。
- 缓存两套 `Narrow`（`exact` 与 `fuzzy`），各存主索引命中 id `Arc<Vec<u32>>` + Delta 命中 id + `delta_version`/`delta_len`；下次搜索若 Delta 未变，则 `within = 旧命中 + 新增 Delta 项`，直接逐节点扫描，跳过第一遍与全量节点。
- 主索引与 Delta 用同一套 `search_with` 扫描；`Delta::path_of` 让移动过的文件夹自带新路径；最终 `merge_hits(main, delta, limit)` 稳定排序（同分主索引优先）并截断到 `limit`。
- `IndexSet::search_until` 给每个盘开一个线程并行查，耗时约等于最慢的盘，再 `best(hits, limit)` 合并。

**伪代码（服务层）**：

```
function search_until(input, clock, wanted, limit, show_hidden, cancel):
    last_query = now()                       // 抑制此时 merge
    delta = shared.delta.read()
    index = delta.main() or progress.partial // 首次建索引期间也能查半成品
    query = Query::parse(input, clock) with wanted(names, best)
    if can_narrow(input):
        (within, within_delta) = narrows.lookup(index, delta, names, show_hidden, input)
    else:
        (within, within_delta) = (None, None)
    collect = can_store(input)
    result = index.search_with(Search{query, limit, show_hidden, threads,
                                      within, collect_matched: collect, cancel}, delta)
    if result.cancelled: return None
    fresh = delta.search(SameSearch but within=within_delta)   // 同一套扫描
    if collect:
        narrows.store(names, input, result.matched, fresh.matched, delta.version(), delta.len())
    return merge_hits(result.hits, fresh.hits, limit)
```

### 1.6 增量更新与 merge

- 主索引不可变；所有变更进入 `Delta`（`base: (Arc<Index>, main_len)`，自带节点列/名字池/位图）。`Delta::search` 复刻主索引扫描，把主索引被改动的项置 `gone`，因此每项只出现一次。
- 变更来源：NTFS USN 日志（`arke-indexd` 管理员服务，命名管道；保存 cursor，重启重放，无需定期重建）；Linux fanotify；无服务时递归 watcher。路径先经 `skipped_folder_of` 按 `BuildRules::skips_folder` 过滤，再 `stat`（只取属性，不触发云下载），不在索引范围的新闻直接丢弃。
- 变更积累到主索引大小的 1/16（`CHANGE_PART=16`、`RECORD_BYTES=256`、下限 1024 条），且距上次 merge 时间 ≥ 100×上次耗时（总占比 ≤1%）、机器空闲时，`MergePlan` 不重扫磁盘直接折叠出新的 `ARKEIDX9`（`merge_policy.rs`）；变更量达 2× 阈值则立即重建而非逐条记录。
- 搜索路径上 `cancel: AtomicBool` 每 16K 块检查一次，用户继续打字即刻放弃旧查询。

---

## 2. 排除指定文件夹方案

### 2.1 四层排除体系

| 层 | 位置 | 行为 | 典型例子 |
| --- | --- | --- | --- |
| ① 永不进入的系统目录 | `index.rs::SKIP_DIRS` + `is_snapshot_name` | 连目录本身的条目都不进索引 | `$recycle.bin`、`system volume information`、NAS 快照 `#snapshot`/`.snapshot`/`@eadir`、`@GMT-yyyy.mm.dd-hh.mm.ss` |
| ② 用户排除 + 默认排除 | `BuildRules::excluded` / `DefaultExclusions` | **目录本身可搜到，标记 `FLAG_PRUNED`，不索引其内容**；可统计目录大小 | 用户在设置里加 `D:\Media`；`%TEMP%`、`Cache`（仅系统目录下）、`WinSxS`、`Prefetch`、`User Data`、Arke 自身目录 |
| ③ 构建目录开关 | `BuildRules::skip_build_dirs` + `BUILD_DIRS` / `build_dir_rule` | 同样只保留目录本身；`target` 仅在同层有 `Cargo.toml` 时排除，`bin`/`obj` 仅在同层有 `.csproj`/`.fsproj`/`.vbproj` 时排除 | `node_modules`、`.git`、`__pycache__`、`.venv`、`.next`、`.turbo` |
| ④ 整盘跳过 / 网络盘排除 | `settings.search_skipped_drives` / `search_network_excluded`、`IndexOptions::max_items`（网络盘 2M） | 根本不建立该 root 的索引，或限制条目数 | 关闭某盘开关、某 NAS 不加入索引 |

**语义要点**：用户排除与默认排除都是「剪枝」而非「删除目录」。目录节点保留、带 `FLAG_PRUNED`；MFT 全卷 listing 时还能把被跳过目录内的文件总计记入 `skipped_ids`/`skipped`（`start_skipped` / `count_skipped`，按 4096 字节簇估算磁盘占用），因此「属性 → 文件夹大小」仍能给出整盘大小而不必遍历被排除目录。

### 2.2 唯一裁决函数：`BuildRules::skips_folder`

建索引、merge、运行期变更记录、规则对齐**全部走同一个函数**，保证「一处排除、处处一致」（源码注释中的 #2007 / #2009）：

```rust
// crates/core/src/index.rs:446-548
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildRules {
    pub skip_build_dirs: bool,
    pub excluded: Vec<PathBuf>,        // 用户排除：目录本身可搜，内容不进索引
    pub max_items: Option<usize>,
    pub defaults: DefaultExclusions,   // 默认排除，可按 id 加回
}

impl BuildRules {
    /// 参数惰性求值：name_lower 先判便宜规则，只有可能需要路径时才调用 path()，
    /// 只有构建目录规则需要兄弟文件名时才调用 beside()。
    pub fn skips_folder(
        &self,
        name_lower: &str,
        path: impl FnOnce() -> PathBuf,
        beside: impl FnOnce(fn(&str) -> bool) -> bool,
    ) -> bool {
        if self.skip_build_dirs {
            match build_dir_rule(name_lower) {
                Some(BuildDir::Named) => return true,
                Some(BuildDir::Beside(marks)) if beside(marks) => return true,
                _ => {}
            }
        }
        if !self.may_exclude(name_lower) && !self.defaults.may_take(name_lower) {
            return false;           // 名字都不同，无需构造路径
        }
        self.excludes_folder(&path())
    }

    fn may_exclude(&self, name_lower: &str) -> bool {
        self.excluded.iter().any(|e| {
            e.file_name().is_none_or(|n| eq_ignore_case(&n.to_string_lossy(), name_lower))
        })
    }
    pub fn excludes_folder(&self, dir: &Path) -> bool {
        self.excludes(dir) || self.defaults.excludes(dir)
    }
    /// 排除列表指纹：排序去重后按 path::key 做 FNV-1a；保存进索引头，变更即失效
    pub fn fingerprint(&self) -> u32 {
        if self.excluded.is_empty() { return 0; }
        let mut keys: Vec<String> = self.excluded.iter().map(|p| path_key(p)).collect();
        keys.sort(); keys.dedup();
        let hash = keys.iter().fold(crate::hash::FNV1A_START, |h, k| {
            crate::hash::fnv1a_more(crate::hash::fnv1a_more(h, k.as_bytes()), &[0])
        });
        ((hash ^ (hash >> 31) ^ (hash >> 62)) as u32 & 0x7FFF_FFFF).max(1)
    }
    fn excludes(&self, dir: &Path) -> bool {
        !self.excluded.is_empty() && {
            let key = path_key(dir);
            self.excluded.iter().any(|e| path_key(e) == key)
        }
    }
    pub fn is_inside_excluded(&self, path: &Path) -> bool {
        self.excluded_folder_of(path).is_some()
            || (!self.defaults.is_empty()
                && path.ancestors().skip(1).any(|dir| self.defaults.excludes(dir)))
    }
    pub fn excluded_folder_of(&self, path: &Path) -> Option<&Path> {
        if self.excluded.is_empty() { return None; }
        let key = path_key(path);
        self.excluded.iter().find(|e| {
            let e = path_key(e);
            key != e && crate::path::key_within(&key, &e)
        }).map(PathBuf::as_path)
    }
}
```

路径比较全部经 `crate::path::key`：小写、统一 `/`→`\`、去 `\\?\`、去末尾分隔符；`key_within` 按整段边界判断，避免 `C:\ab` 误匹配 `C:\a`。因此 `c:\Games\` 与 `C:\Games` 等价。

### 2.3 默认排除规则（绑定系统目录，不误伤同名目录）

`crates/core/src/index/defaults.rs` 的 9 条规则，`DefaultRule { id, places, names, keys, finds }`：

| id | 查找方式 | 范围 |
| --- | --- | --- |
| `temp` | 目录本身 | `%LOCALAPPDATA%\Temp`、`%SystemRoot%\Temp`、`%TEMP%`/`%TMP%`（若不是整盘或包含用户目录） |
| `cache` | 指定名字 | `%LOCALAPPDATA%`、`%APPDATA%`、`%ProgramData%`、`%SystemRoot%` 下的 `cache` / `code cache` / `gpucache` / `cache_data` / `shadercache` |
| `browser` | 指定名字 | `%LOCALAPPDATA%` 下的 `user data` |
| `prefetch` | 目录本身 | `%SystemRoot%\Prefetch` |
| `updates` | 目录本身 | `%SystemRoot%\SoftwareDistribution` |
| `appcompat` | 目录本身 | `%SystemRoot%\appcompat` |
| `winsxs` | 目录本身 | `%SystemRoot%\WinSxS` |
| `containers` | 目录本身 | `%ProgramData%\Microsoft\Windows\Containers` |
| `arke` | 目录本身 | Arke 自己的设置/日志/缓存/索引目录（避免自身写入被识别为文件变更） |

`DefaultExclusions::new(known, added_back)` 允许在设置里按 id 加回任意规则；`may_take` 先用名字集合快速否决（绝大多数目录无需生成路径），再 `rule_of` 用 `path::key_within` 精确判定（且规则位置本身不被排除）。

### 2.4 排除在建索引 / 增量 / 合并中的落地

**（a）遍历剪枝**（`crates/core/src/index/build.rs::add_entries`）：

```rust
fn add_entries(&mut self, parent, parent_path, entries, rules, enters, mut descend) -> Vec<u32> {
    let skip_build_dirs = rules.skip_build_dirs;
    let siblings: Vec<&str> = if skip_build_dirs {
        entries.iter().map(|e| e.sort_key.as_ref()).collect()   // 构建目录规则需要兄弟名
    } else { Vec::new() };
    let mut here: Option<Cow<Path>> = parent_path.map(Cow::Borrowed); // 路径惰性构造
    for entry in entries {
        let build_dir = entry.kind == EntryKind::Dir
            && rules.skips_folder(
                &entry.sort_key,
                || here.get_or_insert_with(|| Cow::Owned(self.path_of(parent))).join(&*entry.name),
                |marks| siblings.iter().any(|s| marks(s)),
            );
        let mut flags = 0;
        if entry.is_dir_like() { flags |= FLAG_DIR; }
        if entry.is_hidden() { flags |= FLAG_HIDDEN; }
        if matches!(entry.kind, EntryKind::Link { .. }) { flags |= FLAG_LINK; }
        if cloud_file(entry) { flags |= FLAG_CLOUD; }
        let id = match self.push_item(parent, &entry.name, flags, size, mtime, attrs) {
            Some(id) if enters(entry) && !build_dir && descend(id, entry) => id,
            Some(id) => {
                if entry.kind == EntryKind::Dir {
                    self.nodes.owned()[id as usize].add_flags(FLAG_PRUNED); // 目录保留，内容剪掉
                }
                if build_dir && enters(entry) { id | RULE_SKIPPED } else { NO_PARENT }
            }
            None => NO_PARENT,
        };
        out.push(id);
    }
    out
}
```

- `RULE_SKIPPED`（`1<<30`）标记「被规则跳过但遍历本会进入」的目录。全卷 MFT listing 中 `add_listing` 看到 `RULE_SKIPPED` 就调 `start_skipped(id)` 分配 `IN_SKIPPED + k`，其下所有条目只经 `count_skipped` 累加字节/簇/文件数/分类大小，不生成节点（但仍保留目录大小统计）。
- 普通目录遍历中 `descend` 不会进入这些目录；`descends_into` 拒绝符号链接/junction/云占位目录/隐藏+系统目录；`lists_into` 在 MFT listing 中额外允许云占位目录（纯元数据，不触发云下载）。
- 失败迁移 `copy_subtree` 复制旧索引子树时也重新跑 `skips_folder`，新排除的目录不再带出内容。

**（b）变更录制前丢弃**（`index_service/changes.rs`）：

- `skipped_folder_of(path)` 逐段走 `skips_folder`，命中即返回该被排除前缀，变更在 `stat` 之前就被丢弃；`record_tree` / `record_renames` / `pruned_folders` 同样用 `skips_folder`。
- `has_project_file` 缓存同目录项目文件判定，避免每次变更重扫父目录。

**（c）合并时重判**（`index/merge.rs`）：合并 Delta 时，目录若 `!entered()` 则加 `FLAG_PRUNED`，`skipped_build_dirs` / `excluded_hash` 更新为当前规则指纹。

**（d）实时改排除列表、不重建**（`IndexService::set_excluded` + `Index::align`）：

```rust
// crates/core/src/index_service.rs:957
pub fn set_excluded(&self, excluded: Vec<PathBuf>) {
    let current = shared.rules();
    let rules = BuildRules { excluded, ..(*current).clone() };
    if rules.fingerprint() == current.fingerprint() { return; }
    *shared.rules.write() = Arc::new(rules);  // 恢复后的变更立刻按新规则录
    shared.align_soon();                       // 后台对齐现有索引
}
```

`Index::align_with` 一次遍历所有节点，对每个目录用 `skips_folder` 比较「之前规则」与「当前规则」：

- 当前排除、之前未排除 → `leave_out_now(id, delta)`：先用 `usage_of_tree` 统计该目录原有大小写入 `since.late`（保证上层文件夹大小仍正确），再 `forget_below_now` 用位图把其下所有节点置 `gone`（搜索直接跳过，1 bit/项，无磁盘 IO）；目录自身保留。
- 之前排除、当前加回 → `take_back_now(id, delta)`：记入 `since.back`，随后 `list_taken_back` 把该目录重新入队，列出内容写进 Delta。
- `align_held` 若加回的目录条目数超过 `burst_limit`（约 2× merge 阈值）或未知，则放弃对齐直接整盘重建；对齐成功后写 checkpoint（含当前 `Followed` 规则），重启用 `Followed::matches` 判断是否需要再次对齐或重建。

**伪代码（排除生效）**：

```
function add_entry(parent, entry, rules):
    prune = entry.is_dir && rules.skips_folder(
        lower(entry.name),
        () => parent_path(parent).join(entry.name),   // 惰性
        marks => siblings.any(|s| marks(lower(s.name))))
    id = push_item(parent, entry.name, flags, ...)
    if prune:
        node[id].flags |= FLAG_PRUNED                 // 目录本身保留可搜
        return id | RULE_SKIPPED                      // MFT listing 走 skipped 统计分支
    return id

function set_excluded(new_list):
    if fingerprint(new_list) == fingerprint(current.excluded): return
    current.rules = new_list                          // 之后所有变更按新规则过滤
    align_soon():
        before = followed.rules
        for each folder node in index:
            skip_before = before.skips_folder(folder)
            skip_now    = current.skips_folder(folder)
            if not skip_before and skip_now:          // 新排除
                since.late[id] = usage_of_tree(id)    // 先记大小，保证上层目录大小正确
                mark_gone(all descendants of id)      // 位图剪除，仅内存
            elif skip_before and not skip_now:        // 加回
                since.back.insert(id)
                enqueue_relist(folder_path)           // 列出内容写进 Delta
        if 加回条目数 > burst_limit: rebuild()         // 太多则重建更快
        followed = current; write_checkpoint()
```

### 2.5 用户侧配置入口

1. **设置 › 搜索**（`search_page.rs` / `exclude_box.rs`）：
   - 排除框输入部分目录名即可，直接用 `folder: <typed>` 查现有索引，最多列 6 个候选（向索引要 60 个再过滤）；输入绝对路径则 `fs.stat` 校验目录存在。过滤掉盘根、网络路径、已排除或受父排除影响的目录。Enter 选第一个。
   - 索引状态区列出近一小时最忙的目录（`hot_folders`，阈值 200 次/小时，每盘最多 5 个），可勾选批量排除，已排除的单独显示并可一键加回。
   - 「跳过构建目录和包缓存」开关（默认关）对应 `search_skip_build_dirs`。
   - 默认排除规则可在设置里按 id 加回（`search_defaults_added_back`）。
2. **文件夹右键菜单**（`explorer/menu/commands.rs` → `global_search::toggle_local_exclusion`）：「从本机搜索中排除 / 包含」，直接增删 `settings.search_excluded`；若父目录或整盘已排除，则不允许在此单独加回。
3. **盘级开关**：`settings.search_skipped_drives`（整盘不建索引）、`settings.search_network_excluded`（网络位置不建索引）。
4. **集成 API**：`arke --api` 的 `search` 与界面共用同一索引与排除规则，且只返回精确匹配。

---

## 3. 端到端伪代码总览

```
══════════════ 建索引（后台线程，低 I/O 优先级）══════════════
roots = 本地固定盘 - search_skipped_drives
rules = BuildRules(skip_build_dirs, excluded, defaults=DefaultExclusions-new(added_back))
for root in roots:
    try arke-indexd 直读 NTFS $MFT 全卷 listing（4MB/请求，读解析重叠）
    catch (ReFS / 无服务 / 失败): 目录遍历（SSD 并行多线程；机械盘每盘 1 线程深度优先）
    for each (parent, children) in listing:
        for entry in children:
            if entry is dir and rules.skips_folder(lower(name), lazy_path, lazy_siblings):
                keep node with FLAG_PRUNED
                if listing: 只累加 skipped 统计，不建子节点
                else: 不 descend
            else if descends_into(entry) / lists_into(entry):
                push node, enqueue children
写 ARKEIDX9（header + 8 对齐列 + 扩展区，含 excluded_hash 与 Followed 规则）

══════════════ 查询（每次按键，可取消）══════════════
query = Query::parse(input, clock)          // 文本 + ext/size/dm/type/globs/best
if can_narrow(input) and 缓存可复用:
    within = 上次命中 ids (+ Delta 新增项)  // 逐节点，跳过第一遍
else:
    if 有名字模式 and first_pass_pays(query):
        first = 并行扫 4096 个不同名字/片，掩码筛 + nucleo + 拼音 → 位图 NameMatches
    for 16K 节点块 in 常驻线程池:
        id → first.get(name) 或 掩码筛 + entry_score
        → Query::accepts → gone 位图 → hidden → BestBy → 线程局部 Top-K 堆
    finish: 合并 Top-K → 仅对赢家拼路径、判 dir_part、剔除精确项、算高亮
Delta 用同一套扫描；merge_hits 稳定合并；IndexSet 多盘并行后取 best(K)
```

---

## 4. 关键文件速查

| 文件 | 职责 |
| --- | --- |
| `crates/core/src/index.rs` | `Index`、`Node`、`BuildRules`、`skips_folder`、BUILD_DIRS/SKIP_DIRS、内存预算 |
| `crates/core/src/index/search.rs` | 两遍扫描、`first_pass_pays`、`NameMatches`、`Rank`、`PathMatcher` |
| `crates/core/src/index/storage.rs` | 列式 `Column`/`Names`、名字池条目、`char_mask`、`Needle`、拼音存储 |
| `crates/core/src/index_query.rs` | `Query::parse`、过滤器、`NameMatch`、`BestBy`、chips |
| `crates/core/src/index/persist.rs` | `ARKEIDX9` 格式、`mmap` 打开、`Readahead`、规则扩展区 |
| `crates/core/src/index/build.rs` | `walk` / `add_entries` / `add_listing` / `start_skipped` / `count_skipped` |
| `crates/core/src/index/delta.rs` | `Delta`、`record*`、`search`、`merge_hits` |
| `crates/core/src/index/gone.rs` | `Since` 删除位图、`align_with`、`leave_out_now`、`take_back_now` |
| `crates/core/src/index/merge.rs` | `MergePlan`：合并 Delta 重判排除规则 |
| `crates/core/src/index/tree.rs` | `Children` 父子表、`items_under` |
| `crates/core/src/index/defaults.rs` | 9 条默认排除规则、`KnownFolders` |
| `crates/core/src/index_service.rs` | 服务主循环、`set_excluded`、`Followed` |
| `crates/core/src/index_service/search.rs` | `search_until`、narrow 缓存、`frecent_hits` |
| `crates/core/src/index_service/changes.rs` | `skipped_folder_of`、变更录制与丢弃 |
| `crates/core/src/index_service/align.rs` | 排除规则变化时的原地对齐 |
| `crates/core/src/index_service/merge_policy.rs` | 1/16 阈值、1% 时间预算、空闲判定 |
| `crates/core/src/index_service/set.rs` | `IndexSet`：多盘并行查询、`set_excluded` 广播 |
| `crates/indexd/src/mft.rs` | NTFS `$MFT` 直读（4 MB 请求 + 读解析重叠） |
| `crates/app/src/global_search.rs` | 开关、root 发现、设置同步、`local_index_options` |
| `crates/app/src/workspace/settings_panel/exclude_box.rs` | 排除目录输入框（用索引反向查找目录） |
| `crates/app/src/workspace/settings_panel/search_page.rs` | 设置页与热点目录排除列表 |
| `docs/search.md` | 搜索语法用户文档 |
