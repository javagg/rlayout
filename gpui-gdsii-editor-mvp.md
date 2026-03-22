# gpui + GDSII 高性能版图编辑器（MVP）总结与 Coding Agent 指导文档

> 目标：使用 **gpui（Zed 的 UI 框架）** 开发一个跨平台（Windows / Linux / macOS）的 **GDSII 版图编辑器**，以“编辑为主”为导向，在大规模数据与潜在超深层级（hierarchy）情况下仍可交互。  
> MVP 重点命令：**move / delete / boolean（方案 A：仅矩形）**  
> 日期基准：2026-03-21

---

## 1. 结论与核心策略（必须遵循）

- **可行，但难点不在 UI，而在内核**：几何/索引/增量渲染/命令撤销/流式加载/深层级局部展开。
- gpui 的定位：负责“壳 + 高性能画布 + 输入交互 + 面板”，**不要让 UI 直接改数据库**。
- Rust 核心：负责 GDS 解析/写出、版图数据库、几何、空间索引、编辑命令、渲染数据准备。
- Python：用于自动化与插件脚本，优先采用 **命令驱动 API（IDs/handles）**，避免 Python 直接持有大量 Rust 引用导致生命周期/线程问题。
- **Boolean 降风险**：MVP 只做 axis-aligned rectangles（方案 A），并且要有严格的范围限制 + 后台执行 + 可取消（至少不阻塞 UI）。

---

## 2. MVP 范围定义（产品行为边界）

### 2.1 必须具备的能力
- 打开 GDSII（先支持子集即可，但要能打开真实工程文件并交互）
- 基本层级浏览（支持深层级的“局部展开”）
- 视口渲染：分块（tile）+ LOD（缩放级别简化）
- 选择系统：点选/框选、多选、层过滤/锁定
- 编辑命令：
  - **Move**：拖拽/输入 dx dy，支持 grid snap
  - **Delete**：删除选中 shapes/instances
  - **Boolean（Rect-only）**：union/subtract（受限版）
- Undo/Redo（命令栈）
- 保存为 GDSII（同样按 MVP 子集写出）

### 2.2 重要非目标（MVP 不做或弱做）
- 完整 polygon boolean 的鲁棒性与海量数据性能（后续扩展）
- 全量 flatten 整个层级（禁止作为默认策略）
- 跨 cell / 跨 layer 的 boolean（MVP 禁止）

---

## 3. 架构与模块划分（crate 级别建议）

> 原则：**核心与 UI 分离**，UI 只发送命令；核心对外暴露稳定接口；便于后续更换 boolean 实现或升级 polygon。

建议 crates：

1. `gds_io`
   - GDSII 读取/写入（MVP 子集即可）
   - 支持按 cell 逐步/惰性加载的结构预留

2. `layout_db`
   - 版图数据库：Cells / Instances / Shapes / Layers
   - 稳定 ID：`CellId / InstId / ShapeId / LayerId`
   - 事务/版本号：支持“命令提交 -> 新版本”，便于后台任务校验过期

3. `geom`
   - 几何类型与基础运算（bbox、变换、判交、裁剪辅助）
   - MVP 强制使用整数坐标
   - 核心矩形类型：
     - `RectI64 { x1, y1, x2, y2 }`（建议 half-open 表示）

4. `spatial_index`
   - 每 cell/每 layer 的空间索引（R-tree/BVH/网格索引均可，先实现可用版本）
   - 功能：视口查询、hit-test 候选检索、增量更新（删除/移动）

5. `edit_engine`
   - Command pattern：move/delete/boolean 命令 + undo/redo
   - Selection model（选择集存储 ShapeId/InstId）
   - 与 `layout_db` 通过事务接口交互，禁止 UI 直接 mutate db

6. `render`
   - 将视口查询结果转换为 GPU-friendly batch
   - tile 缓存：按 tile 记录 batch + dirty 标记
   - LOD：缩放小时只画 bbox/简化，放大才画细节

7. `py_api`
   - pyo3 绑定（Python 调用 edit_engine 的命令接口）
   - Python 侧只持有 IDs（handles），通过 Rust API 查询实体信息

8. `app`（gpui）
   - 窗口/画布/输入/快捷键/工具栏/面板
   - 负责把用户操作映射成 edit_engine 命令与后台 jobs

---

## 4. 线程模型与一致��（大规模 + UI 不冻结）

- UI 线程：gpui event loop + 绘制提交
- 后台线程（任务队列）：
  - GDS 解析/写出
  - 索引构建/重建、增量维护
  - boolean 计算
  - Python 脚本执行（至少保证不会阻塞 UI）
- 一致性建议：
  - `layout_db` 维护 `version`（单调递增）
  - 后台 job 保存 `input_version`
  - job 完成回 UI 线程提交命令前校验版本：
    - 不一致：提示过期或要求重跑（MVP 可简单提示）

---

## 5. 深层级（hierarchy）处理原则（必须遵守）

- **禁止默认 flatten 全设计**。
- 渲染与拾取采用“视口驱动的局部展开”：
  - 只展开当前视口可见实例
  - 同一 cell 的 tile/batch 可复用，实例只套 transform
- 对 instance 的变换（平移/旋转/镜像）采用变换传递：
  - MVP 可先支持常见 90°/镜像，避免任意角度

---

## 6. Boolean（方案 A：Rect-only）MVP 详细要求

### 6.1 支持范围与限制（必须实现）
- 操作：`union` 与 `subtract`（实现顺序可 union -> subtract）
- **仅限**：axis-aligned rectangles
- **仅限**：同一 `CellId`、同一 `LayerId` 内执行
- 输入规模限制（建议参数化）：
  - 最大 rect 数量（例如 2k/20k 逐步提高）
  - 或最大总点数（rect 点数固定，可用数量控制）
- 强烈建议提供“区域限制”：
  - 用户框一个 region，仅对 region 内的 rect 做 boolean
- 必须后台执行，UI 不阻塞；必要时可取消（至少不冻结）

### 6.2 算法建议（实现优先级）
**Rect Union**：扫描线（x-events）+ 活动 y 区间覆盖并集
- 事件：`x=x1 add(y1,y2)`、`x=x2 remove(y1,y2)`
- 扫描相邻 x 段 `[x_i, x_{i+1})`，把活动 y 区间合并为 disjoint 段，生成条带矩形
- 相邻条带可合并以减少碎片

**Rect Subtract（A\\B）**：对每个 A，查询相交的 B 并逐个切割
- 通过空间索引加速“与 A 相交的 B”
- 单次 rect-rect 差集最多 4 个 rect
- 为避免碎片爆炸：
  - 对 B 数量/区域限制更严格
  - subtract 完后可做一次 union 归并（清碎片）

### 6.3 命令与撤销（必须按事务实现）
Boolean 命令不得在 UI 里直接修改 shapes，必须以事务提交：
- 输入：`ShapeId` 列表（或 A/B 两组）
- 执行：
  1) 校验所有输入为 rect（否则拒绝）
  2) 后台计算得到输出 `Vec<RectI64>`
  3) UI 线程提交 command，在一个事务里：
     - 删除输入 shapes（或按策略保留输入并写入结果层，见“待决策”）
     - 新增输出 rects，返回新 ShapeIds
- Undo：反向操作（删除输出 + 恢复输入）

> 说明：该模型为未来升级 polygon boolean 保持接口与撤销一致性。

---

## 7. Python API（MVP 最小形态，命令驱动）

原则：Python 不直接 mutate db，只通过命令接口。

建议 API（示例）：
- `db.open(path)`, `db.save(path)`
- `db.set_active_cell(cell_id_or_name)`
- `ids = db.selection()` / `db.set_selection(ids)`
- `cmd.move(ids, dx, dy)`
- `cmd.delete(ids)`
- `cmd.boolean_union(ids)` / `cmd.boolean_subtract(ids_a, ids_b)`（按最终语义定）

要求：
- Python 侧使用 `ShapeId/InstId`（整数或字符串编码均可）
- Rust 侧提供查询方法（bbox、layer、type、cell path），Python 只拿结果数据

---

## 8. 8–12 周里程碑计划（Coding Agent 可据此拆任务）

### Week 1：layout_db + edit_engine（无 UI）
- 实现最小 Shapes/Cells/IDs
- move/delete command + undo/redo
- 单元测试：一致性与撤销正确性

### Week 2：gds_io 读取 + 层级目录
- 读取 GDS 子集，建立 cell/instance 引用关系
- 支持按 cell 延迟加载 shapes（至少架构预留）

### Week 3：spatial_index v1
- 视口查询 + hit-test 候选
- move/delete 后增量更新索引

### Week 4：gpui 画布 + render（tile/LOD 框架）
- pan/zoom
- tile 缓存与 dirty 更新机制

### Week 5：选择系统 + move/delete UI 闭环
- 点选/框选/多选
- grid snap
- 快捷键 delete、undo/redo

### Week 6–7：boolean rect-only（后台 job + 命令写回）
- union 优先
- subtract 次之（带碎片控制）
- job 过期校验（db version）

### Week 8：保存 GDS + 三平台验证
- 分 cell 写出，控制内存峰值
- Win/Linux/macOS 基本可用性（输入/快捷键/文件对话框）

---

## 9. 关键风险与硬性验收点

### 风险
- 大数据下索引/渲染/boolean 的性能与内存峰值
- 深层级展开导致的指数级遍历（必须视口驱动）
- boolean subtract 碎片爆炸（必须限制 + 归并）

### 验收点（建议）
- 打开大 GDS：能在可接受时间内进入可交互状态
- pan/zoom：持续交互无明显卡顿
- move/delete：索引与渲染增量更新正确
- boolean（受限条件下）：正确生成结果且可撤销
- 保存并重新打开：结构与几何一致

---

## 10. 待决策项（需要在进入实现前定稿）
Coding Agent 开始实现 boolean 前，需要确认以下两点（否则只能先做默认）：

1. **subtract 语义**：
   - 是 `A \\ B` 还是 `B \\ A`（以及 UI 如何选择 A/B）

2. **boolean 输出策略**：
   - 默认：删除输入 shapes，生成输出 shapes（覆盖式）
   - 或：保留输入 shapes，将输出写到“结果层/临时层”（更易调试）

> 若未确认，默认建议：`A \\ B` 且“覆盖式”（删除输入，生成输出），以便命令与撤销最简单。

---

## 11. 对 Coding Agent 的执行建议（可直接转为任务列表）
- 先从 `layout_db` + `edit_engine` + 单元测试开始，确保命令/撤销闭环。
- 所有跨线程工作都通过 job 队列回 UI 线程提交命令，禁止后台线程直接改 db。
- boolean 必须先实现 rect-only union，再做 subtract；并实现输入限制与区域限制接口（哪怕 UI 先不暴露，core 也要支持）。
- 为未来 polygon boolean 保持接口稳定：boolean 引擎可替换，但 command/事务模式不变。
