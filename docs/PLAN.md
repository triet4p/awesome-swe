# aw-swe — Kế hoạch phát hành v1 và 2.0.0

[Kế hoạch 2.0.0](#ke-hoach-2-0-0) · [Milestone v1](#a-milestones-theo-release) · [Sprint v1](#b-sprints-theo-milestone) · [Các mốc R7–R11 và backlog v1](#ngoài-horizon-v1)

<a id="ke-hoach-2-0-0"></a>

## Kế hoạch phát hành 2.0.0

**Hiện trạng:** Dòng ổn định và GitHub latest vẫn là **1.0.4** ([changelog](../CHANGELOG.md); [trình cài Windows x64](../install.ps1) mặc định `1.0.4`). M0 đã phát hành [**`2.0.0-alpha.1`**](https://github.com/triet4p/awesome-swe/releases/tag/v2.0.0-alpha.1) theo kênh opt-in riêng; [hồ sơ publish](../artifacts/sprint-M0.S2/publish/publication-record.md) xác nhận ZIP tải lại đúng digest và required check `aw-swe-gate` không đổi. **M1 đã hoàn thành** (merge `56366b1`) và phát hành prerelease opt-in [**`2.0.0-alpha.3`**](https://github.com/triet4p/awesome-swe/releases/tag/v2.0.0-alpha.3) từ source `3fd2c64` ([hồ sơ publish](../artifacts/sprint-M1.S2/publish/publication-record.md)); `alpha.2` đã được thay thế và không phát hành. **M2 đã hoàn thành** và phát hành prerelease opt-in [**`2.0.0-alpha.4`**](https://github.com/triet4p/awesome-swe/releases/tag/v2.0.0-alpha.4) từ source `5c5bc57` (gói khóa v4, ZIP SHA-256 `5c0316b9…`; [hồ sơ publish](../artifacts/sprint-M2.S1/publish/publication-record.md)); **M3 đã hoàn thành** và phát hành prerelease opt-in [**`2.0.0-alpha.5`**](https://github.com/triet4p/awesome-swe/releases/tag/v2.0.0-alpha.5) từ source `7220615` (merge `f51ebcb` qua PR #26; ZIP SHA-256 `7534a500…5670694`; [nghiệm thu T11](../artifacts/sprint-M3.S1/M3.S1.T11-summary.md)); **M4 đã hoàn thành** và phát hành prerelease opt-in [**`2.0.0-alpha.6`**](https://github.com/triet4p/awesome-swe/releases/tag/v2.0.0-alpha.6) từ source `ed29a22` (ZIP SHA-256 `958ca0f3…b8aa`; [nghiệm thu T10](../artifacts/sprint-M4.S1/M4.S1.T10-summary.md)); M5 là mốc tiếp theo; M5–M8 chưa phát hành. Bản thử nghiệm không dùng installer ổn định và không thay đường merge.

**Đích:** Trong luồng đã bật tích hợp, agent không phải tự gọi `aw-swe`; hệ thống ghi nhận thay đổi và chỉ xác minh phần cần thiết tại đúng thời điểm, không chạy kiểm tra theo từng sự kiện. Git/CI vẫn dùng được qua CLI không cần agent; không bắt buộc LLM hay daemon. Phạm vi cuối là toàn bộ [S01–S12 và I1–I7](ROADMAP-TO-2.0.0/04-scope.md), không phải một bản MVP. Xem [chỉ mục thiết kế](ROADMAP-TO-2.0.0/README.md), [lộ trình chuyển đổi §§1–5](ROADMAP-TO-2.0.0/13-migration-and-release.md) và [bộ bằng chứng phát hành §4](ROADMAP-TO-2.0.0/14-validation.md#4-bộ-bằng-chứng-phát-hành-và-quyết-định-cuối).

### Mốc, bản phát hành và điều kiện qua mốc

Mỗi mốc có đúng một bản phát hành dự kiến. Bảng xếp theo **thứ tự phát hành**; cột phụ thuộc ghi điều kiện kỹ thuật trực tiếp, không buộc các nhánh độc lập phải làm tuần tự. Các đầu ra và bằng chứng dưới đây là yêu cầu tương lai, không phải kết quả đã có.

| Mốc · bản dự kiến | Phụ thuộc | Giá trị và đầu ra | Bằng chứng để qua mốc |
|---|---|---|---|
| M0 · `2.0.0-alpha.1` | Hợp đồng v1 | Gói tham chiếu opt-in có binary, catalog, fixture và hướng dẫn tái hiện để người thử tự đo baseline v1; không chỉ là bản kiểm kê. | Dùng chính gói đã đóng để lặp lại ca xanh/đỏ/thiếu dữ kiện/không áp dụng. Ghi rõ phiên bản, đầu vào, nguồn policy, bên dùng kết quả, workload và ca chưa đo; không thay đường merge. |
| M1 · `2.0.0-alpha.3` | M0 | Bộ quan sát OMP/Git nhận diện phiên, worktree và snapshot, gom sự kiện để theo dõi đúng thay đổi mà chưa tác động đến workflow. | Tái hiện hai worker, sửa ngoài tool, sự kiện mất/trùng/muộn và restart; đối chiếu đúng snapshot hoặc báo thiếu dữ kiện. Không gửi guidance hay thay gate. |
| M2 · `2.0.0-alpha.4` | M0 | Khám phá chỉ đọc và preview profile, knowledge, cấu hình và policy hiệu lực cho repo mới, repo có lock và repo nhiều ngôn ngữ. | Report giải thích vì sao chọn hoặc bỏ rule và nguồn nào được tin; ca xung đột chứng minh candidate không tự hạ yêu cầu và không có hai nguồn catalog cùng thẩm quyền. |
| M3 · `2.0.0-alpha.5` | M1, M2 | Planner và đường thực thi có phạm vi: chỉ ra việc phải chạy, có thể bỏ hoặc trì hoãn và phần chưa đủ dữ kiện. | Đối chứng không cache trên cùng đầu vào, gồm consumer bị ảnh hưởng dù không sửa và graph thiếu; không còn sai khác không giải thích được, không chạy executable của candidate ngoài quyền. |
| M4 · `2.0.0-alpha.6` | M3 | Tái dùng hoặc ghép lượt xác minh khi bằng chứng phù hợp; state local có thể bỏ, tách khỏi receipt bền vững. | Xóa cache, đổi base/runner/dependency, chạy nhiều worker và nhận kết quả muộn đều không tạo pass sai so với đối chứng lạnh; tắt reuse vẫn xác minh đầy đủ được. |
| M5 · `2.0.0-beta.1` | M1, M2; nối planner để nghiệm thu M6 | Gói tích hợp OMP opt-in có guidance và kết quả gửi đúng người, phân biệt đã cài, đã nạp và sẵn sàng. | Trên OMP thật, thử TUI, headless, có/không CAS và nhiều agent: luồng thường không cần agent gọi CLI, phản hồi không lẫn phiên hay tạo vòng đánh thức; gỡ không phá cấu hình người dùng. |
| M6 · `2.0.0-beta.2` | M4, M5 | Ghép bàn giao task, assessment trên cây tích hợp và kiểm tra Git/CI bằng đầu vào tin cậy, song song với v1 trong đợt thử có giới hạn. | Runner CI sạch trên candidate thật phân biệt ca hợp lệ, ca đỏ bị chặn tại biên kiểm thử và ca thiếu tool chưa đo; không tin cache hay approval do candidate tự khai. Reviewer và operator có bằng chứng riêng, cùng candidate. |
| M7 · `2.0.0-rc.1` | M6 và dữ liệu M0–M6 | Báo cáo xuyên task, nightly khi được cấu hình và lựa chọn lịch kiểm tra theo kết quả đối chứng. | So năm chiến lược trên cùng workload, công bố cả kết quả bất lợi và giới hạn đo. Đối chiếu dữ liệu task thật, có ca không CAS; owner chốt tiêu chí định lượng và chấp nhận đánh đổi **trước** lượt đánh giá cuối. |
| M8 · `2.0.0` ổn định | M7 và bộ bằng chứng chương 14 | Gói ổn định đầy đủ, ma trận tương thích, tài liệu vận hành và đường chuyển từng repo kèm rollback. | Nghiệm thu S01–S12, giữ I1–I7 trên gói đóng thực: OMP thật từ lúc nhận việc đến bàn giao, CLI không agent, CI runner sạch và bằng chứng từ bên có quyền. Kiểm cài mới/nâng cấp/gỡ/rollback; mọi nghĩa vụ bắt buộc chưa đo đều chặn đề nghị phát hành. |

- [M0.S1 — Gói tham chiếu opt-in và baseline v1](plan/M0.S1.md) · `2.0.0-alpha.1` — **đã đóng: deep-review FIX-FIRST** ([review](../artifacts/sprint-M0.S1/deep-review.md)). Giữ các PASS/checkpoint theo phạm vi cũ; chuyển bốn findings và việc xác nhận ZIP mới sang M0.S2; không phân phối ZIP ứng viên cũ.
- [M0.S2 — FIX-FIRST: sửa và đo lại gói tham chiếu](plan/M0.S2.md) · `2.0.0-alpha.1` — **đã hoàn thành, deep review PASS, đã phát hành prerelease opt-in**. Bằng chứng hai shell và các ngoại lệ owner chấp nhận: [deep review](../artifacts/sprint-M0.S2/reviews/sprint-M0.S2-1.md); đối chiếu asset và giới hạn: [hồ sơ publish](../artifacts/sprint-M0.S2/publish/publication-record.md).
- [M1.S1 — Core quan sát Git và giao thức observer](plan/M1.S1.md) · `2.0.0-alpha.2` — **đã hoàn thành**. Bắt đầu với identity repo/linked worktree chỉ đọc, sau đó snapshot theo view, giao thức và batch reconcile.
- [M1.S2 — Adapter OMP/Git opt-in và nghiệm thu observer](plan/M1.S2.md) · `2.0.0-alpha.3` — **đã hoàn thành, đã phát hành prerelease opt-in** ([hồ sơ publish](artifacts/sprint-M1.S2/publish/publication-record.md)). Nối capability/handoff, tín hiệu Git và thử trên gói opt-in; phụ thuộc core S1 và consent pilot. Không thay gate hay phát guidance.
- [M2.S1 — Khám phá repo và preview policy chỉ đọc](plan/M2.S1.md) · `2.0.0-alpha.4` — **đã hoàn thành, đã phát hành prerelease opt-in** (gói khóa v4 sau correction + deep-fix; [hồ sơ publish](artifacts/sprint-M2.S1/publish/publication-record.md)). Nghiệm thu repo mới, repo có lock và repo nhiều ngôn ngữ; không chuyển quyền khỏi gate v1.
- [M3.S1 — Planner và thực thi đúng phạm vi](plan/M3.S1.md) · `2.0.0-alpha.5` — **đã hoàn thành, đã phát hành prerelease opt-in** (merge `f51ebcb` qua PR #26; source khóa gói `7220615`; [nghiệm thu từ ZIP đã khóa](artifacts/sprint-M3.S1/M3.S1.T11-summary.md)). Đối chứng không cache trên cùng đầu vào, không chuyển quyền khỏi gate v1.
- [M4.S1 — Tái dùng và ghép lượt xác minh có đối chứng](plan/M4.S1.md) · `2.0.0-alpha.6` — **đã hoàn thành, đã phát hành prerelease opt-in** (source khóa gói `ed29a22`; [khóa gói T09](artifacts/sprint-M4.S1/M4.S1.T09-summary.md), [nghiệm thu từ ZIP đã khóa T10](artifacts/sprint-M4.S1/M4.S1.T10-summary.md)). Tái dùng/ghép lượt đo có đối chứng lạnh; state local bỏ được, tách khỏi receipt bền vững; không chuyển quyền khỏi gate v1..
- [M5.S1 — Tích hợp OMP opt-in và phản hồi đúng người](plan/M5.S1.md) · `2.0.0-beta.1` — **đã lập kế hoạch, chưa triển khai**.

### Triển khai, tương thích và ngừng đường cũ

- **Quan sát không chuyển quyền.** Chỉ thử trên repo tự nguyện, với phạm vi, dữ liệu thu và thời điểm kết thúc đã thỏa thuận. M1–M4 quan sát/đối chứng trên đầu vào được phép; M5 chỉ bật phản hồi có consent; M6 đối chiếu v1/v2 trên cùng candidate trong thời gian hữu hạn, không biến cả hai thành mặc định. Gate v1 được bảo vệ vẫn có hiệu lực cho đến khi owner duyệt chuyển từng nghĩa vụ sang gate mới; mỗi nghĩa vụ chỉ có một nguồn quyết định tại một thời điểm. Kết quả máy, disposition của reviewer và checkpoint của operator tách biệt, gắn đúng candidate, không chuyển PASS sang candidate khác. Xem [85 — phần còn hiệu lực](research/85-agent-workflow-decision.md) và [86 — quyền sở hữu CLI/connector và workflow CAS](research/86-cli-connector-skills-decision.md).
- **Giữ tương thích theo từng lane.** Bảo toàn các lane CLI độc lập, hợp đồng report/exit v1 và cơ chế xác minh receipt lịch sử trong quá trình chuyển; không gộp verdict của các lane. Thiếu đầu vào, môi trường hay độ phủ bắt buộc là *chưa đo*, không phải *không áp dụng* hay *đạt*; `audit` vẫn không phải gate. Công bố ma trận binary/knowledge/protocol, OMP/CAS, Git, OS và runner theo bằng chứng, không suy hỗ trợ từ bản thử.
- **Chỉ ngừng phần cũ khi có đường thay thế đã chứng minh.** Ở M8, bỏ lời nhắc gọi lệnh thủ công chỉ trong luồng đã chuyển và đủ độ phủ; giữ CLI/connector cho vận hành thủ công. Chỉ gỡ required job cũ sau khi job thay thế đã được owner duyệt, chạy được và thực sự bắt buộc trên đúng nhánh; diễn tập khôi phục gate cũ hoặc xác minh độc lập không cache, kể cả rollback gián đoạn, mà không mở khoảng trống bảo vệ. Nếu đổi schema/nguồn policy, chuyển bên đọc, parser, tài liệu và fixture trước khi ngừng contract cũ; chỉ bỏ format receipt cũ khi còn xác minh được record lịch sử và owner đã duyệt. Không xóa cấu hình người dùng hay file ngoài quyền sở hữu. Thu hồi harness chạy song song/replay tạm khi ca tái hiện đã vào bộ hồi quy và bằng chứng kiểm toán được giữ lại.
- **Chi phí là nghiên cứu, không phải ngưỡng đã duyệt.** Theo [chương 12](ROADMAP-TO-2.0.0/12-research-and-metrics.md), đo thời gian phản hồi/chờ, công lặp, token và lỗi bỏ sót/chặn nhầm trên cohort có điều kiện đo rõ; không đổi độ phủ hay quyền để đạt số đẹp. Chỉ áp dụng ngưỡng đã được phê duyệt trước đánh giá cuối. Kế hoạch này không cấp quyền phát hành, cài/bật tích hợp, thay CI hay đổi policy.

## Dòng v1 — Kế hoạch và lịch sử

Nguồn: [50 — decisions](research/50-decisions.md), [55 — scope/registry](research/55-scope-and-registry.md), [70 — architecture](research/70-architecture.md), [75 — plugin case](research/75-plugin-case.md), [20 — adapters](research/20-lang-adapters.md). Binary `aw-swe`, workspace Rust với crate `swe-*`, policy dự án trong `.swe/`.

## A. Milestones theo release

Các lệnh dưới đây là giao diện nghiệm thu phải có khi release tương ứng đóng, chưa phải lệnh của repo hiện tại. Chạy từ root với toolchain đã pin. `cargo xtask release-check` chạy các ca độc lập trên fixture Git nhỏ có base/head thật, gọi chính binary và kiểm exit code, finding và `runs[]`; không dùng verdict giả. Các tên sprint như `pilot` và `scope-registry` chọn từng nhóm ca của cùng một bộ kiểm; `cargo xtask release-check r<N>` gom toàn bộ ca của các sprint thuộc release đó (trừ sprint cắt được nếu đã cắt), cộng các gate hồi quy từ release trước và ca tích hợp release. Không có bộ test riêng cho milestone. Exit `0` chỉ khi mọi kỳ vọng khớp; sai kỳ vọng hoặc không dựng được fixture ⇒ khác `0`. Với chính `aw-swe check`: `0` = đủ required run và không có blocker; `1` = vi phạm; `2` = required run không hoàn tất, kể cả khi có blocker khác.

Core floor tính **cộng dồn**, theo ba trục: boundary = `DEP-001`, verifier = `TST-006`, legibility = `SUP-001`. Từ R2, mỗi lệnh nghiệm thu phải gọi `aw-swe doctor --coverage`; ma trận phải có cả ba binding đã chạy fixture cho từng ngôn ngữ công bố. Thiếu binding, đường extraction hoặc coverage thực ⇒ `gap`, job required đỏ. Có adapter hoặc native tool xanh không tự tính là đạt floor.

### Phạm vi v1

- **Có sprint binding:** `DEP-001`, `DEP-002`, `DEP-004`, `TST-006`, `SUP-001`, `SUP-002`, `SUP-003`, `CFG-001`, `CFG-002`, `SCP-001`, `SCP-002`, `SCP-004`, `DOC-005`, `HYG-001`, `HYG-002`, `HYG-004`.
- **Không bind thành gate:** ship sáu skill `DEP-006`, `DEP-007`, `TST-003`, `TST-005`, `DOC-002`, `DOC-004`; `DEP-008` chỉ là ứng viên ratchet trong audit, có thể cắt audit mà không đổi gate.
- **Cắt khỏi binding riêng v1:** `DEP-003`, `DEP-005`, `TST-001`, `TST-002`, `TST-004`, `SUP-004`, `SCP-003`, `DOC-001`, `DOC-003`, `HYG-003` (gộp, giữ ở advisory/note, bỏ hoặc chưa mở opt-in theo `50` §2).

### R1 — Pilot có gate thật

Suppression trần và thay đổi ngoài scope đã duyệt có thể chặn luồng dù native lint xanh; thiếu lượt kiểm bắt buộc không được tính là pass.

- **Exit:** `cargo xtask release-check r1`. Trên cùng một diff Python có `import os  # noqa`, chạy Ruff đã pin với `F401,RUF100`: native exit `0`; `aw-swe check` exit `1` với `SUP-001` và lượt Ruff hoàn tất. Giữ nguyên diff, môi trường chỉ bỏ Ruff: `aw-swe` exit `2` và báo lượt required thiếu tool. Khôi phục Ruff rồi bỏ import thừa thay vì đổi suppression: `aw-swe` exit `0`. Ca riêng chứng minh RUF100 vẫn bắt `noqa` ghi mã cụ thể nhưng thừa. Scope: rename có một đầu ngoài allow và path bị forbid ⇒ `1`; scope đúng ⇒ `0`; thiếu manifest hoặc base lỗi khi scope bắt buộc ⇒ `2`. Registry phải xác thực binding/fixture thật, báo unknown key mà không crash; ca pin sai không được xanh, grant thiếu shape không được tính hợp lệ, file vượt budget chỉ advisory.
- **ID:** `SUP-001`, `SUP-002` (shape), `CFG-002`, `SCP-001`, `DEP-004` (advisory); RUF100 là lượt native bắt buộc của pilot, chưa claim toàn bộ `SUP-003`.
- **Core floor:** chưa có; Python mới chứng minh legibility.
- **Trước R2:** chốt verdict, lượt native và gate CI trên một failure thật trước khi mở rộng coverage Python.

### R2 — Python có core floor và gate PR được bảo vệ

Python chặn cạnh mới tạo cycle, import trái topology khai báo, stage test bắt buộc thu thập rỗng và schema đã đăng ký thiếu description; policy cũng chặn thay đổi không đạt hygiene/budget mà không để PR tự nới gate.

- **Exit:** `cargo xtask release-check r2`. Fixture từ base có cycle cũ không đổi ⇒ `0`; cạnh mới tạo cycle ⇒ `1` kèm cycle path; cạnh bị deny ⇒ `1`, cạnh hợp lệ lân cận ⇒ `0`. Stage pytest khai báo thu thập zero hoặc thiếu mapping CI bắt buộc ⇒ `1`; có test và job tương ứng ⇒ `0`; môi trường bắt buộc hỏng ⇒ `2`. Head nới policy, rule, exception, workflow hoặc pin: verdict vẫn theo base, có `CFG-001 policy-changed` và require approval độc lập, không lấy approval từ head. Ma trận đủ hàng Python. Ca `SUP-003` chỉ xác nhận Ruff × phiên bản pin × form `noqa` đã khai; form chưa hỗ trợ phải hiện rõ.
- **Ca bổ sung trong cùng lệnh:** Path tuyệt đối thuộc form cấm, secret fixture nhận ra bởi scanner đã pin và path tracked bị policy cấm ⇒ `1` từng ca; finding secret phải che giá trị. Path thuộc deployment contract và artifact được policy cho ship không bị chặn. Commit vượt 800 dòng nhưng dưới 2000 ⇒ warn, không block; commit vượt 2000 ⇒ `1`. Schema export đã đăng ký thiếu description ở field bắt buộc ⇒ `1`; đủ description hoặc schema không đăng ký ⇒ `0`.
- **ID:** kế thừa R1; thêm `DEP-001`, `DEP-002`, `TST-006`, `CFG-001`, `SUP-003` (đơn vị đã bind), `SCP-002`, `DOC-005`, `HYG-001`, `HYG-002`, `HYG-004`.
- **Core floor:** Python.
- **Trước R3:** Python cung cấp hợp đồng fixture đỏ/xanh và cách báo vùng yêu cầu so với vùng thực kiểm để đối chiếu adapter thứ hai.

### R3 — Rust có core floor và thay đổi theo seam

Rust phải qua cùng ba trục core; một task có UC đã khai không được lan ra ngoài seam, dù mọi path vẫn nằm trong scope rộng hơn.

- **Exit:** `cargo xtask release-check r3`. Ma trận đủ Python và Rust. Fixture Rust chứng minh cạnh module mới tạo cycle, zero collection ở stage đã bind và suppression rộng lần lượt ⇒ `1`, với ca lân cận hợp lệ ⇒ `0`; `cargo metadata` lỗi ở lượt required ⇒ `2`. Fixture seam derive từ diff tham chiếu rồi check: path ngoài seam hoặc một đầu rename/copy chạm `deny` ⇒ `1`; chỉ chạm path hợp lệ và path `exclude` ⇒ `0`; khai UC nhưng thiếu seam ⇒ `2` ở lượt required; không khai UC thì không áp `SCP-004`.
- **ID:** kế thừa R2; bind `DEP-001`, `TST-006`, `SUP-001` cho Rust; thêm `SCP-004`.
- **Core floor:** Python, Rust.
- **Trước R4:** hai adapter và scope/seam xác lập phần host phải sở hữu; plugin chỉ bổ sung vocabulary riêng của repo, không nhận quyền phán scope hay verdict.

### R4 — Convention riêng chạy qua verifier có bảo vệ

Một convention của project có thể chặn merge mà không rebuild host; candidate không được tự thay verifier. CLI cài sáu skill có trigger cụ thể và lệnh kiểm cuối; kết quả chỉ chứng minh predicate mà gate quan sát, không thay phán quyết review.

- **Exit:** `cargo xtask release-check r4`. Chạy plugin mẫu bằng host đã build: tên `@tool` trùng với tên ở file không đổi ⇒ `1` với đúng namespace; tên hợp lệ ⇒ `0`. PR đổi manifest, rule hoặc code plugin: vẫn chạy bản từ base và báo `CFG-001`; plugin chỉ có ở head không được thực thi. Với binding required, schema sai, timeout, rule không khai, thiếu run hoặc sai major ⇒ `2` kèm lý do; ca ghi file bị `aw-swe plugin test` từ chối. Host mới chạy được cả template cũ đã check-in. Trong home cô lập, `aw-swe skills install` cài đúng bundle offline vào `~/.agents/skills`; `--source` dùng bundle được chỉ định, marker khớp version/hash và `aw-swe skills status` nhận ra file đã sửa sau cài.
- **Ca skill trong cùng lệnh:** Bundle mặc định đã cài phải chứa đủ đúng sáu file theo R4.S3; từng file có trigger cụ thể và kết thúc bằng `aw-swe check --changed "$base"` (kèm preamble đặt `base`) theo `40` §3. `aw-swe skills status` phải báo hash khớp cho cả sáu file ngay sau cài và báo drift đúng file khi fixture sửa tay một skill. Bundle rỗng, thiếu file, thiếu lệnh cuối hoặc không phát hiện drift ⇒ không đạt R4.
- **ID:** kế thừa R3; mở rộng `CFG-001` sang plugin; ship skill cho `DEP-006`, `DEP-007`, `TST-003`, `TST-005`, `DOC-002`, `DOC-004` mà không bind thành gate. Protocol v1 và phân phối skill theo `70` §0, §4, §7, không gán ID mới.
- **Core floor:** Python, Rust.
- **Trước R5:** đã có đường riêng cho vocabulary/framework để adapter Java giữ phần core ở graph/stage/suppression, không đưa convention riêng vào catalog chung.

### R5 — Java có core floor

Java chặn cycle theo graph khai báo, stage test cấu hình nhưng thu thập rỗng và suppression rộng; không mượn kết quả compile xanh làm bằng chứng coverage.

- **Trạng thái: DONE.** [R5-DEEP-A5 PASS](../artifacts/deep-review-R5/R5-deep-a5.md); exit chain tip `4bb786a7`. [Bàn giao R5.S1](plan/R5.S1.md#dependencies-và-bàn-giao) chuyển sang R6 với contract coverage theo build/project unit, required incomplete/gap và prepared-group composition đã chứng minh.

- **Exit:** `cargo xtask release-check r5`. Ma trận đủ Python, Rust, Java. Fixture Java: cạnh mới tạo cycle ở package/slice đã khai, stage Surefire thu thập zero và `@SuppressWarnings("all")` lần lượt ⇒ `1`; ca lân cận hợp lệ ⇒ `0`. Thiếu JDK hoặc Maven ở lượt required ⇒ `2`. Không tính graph class/package là bằng chứng đã kiểm boundary file-level.
- **ID:** kế thừa R4; bind `DEP-001`, `TST-006`, `SUP-001` cho Java; pin invocation theo `CFG-002`.
- **Core floor:** Python, Rust, Java.
- **Trước R6:** chuẩn hoá việc báo coverage theo đơn vị build/project trước khi thêm extraction phụ thuộc compilation database của C++.
- **Kế hoạch:** [R5.S1](plan/R5.S1.md) — activation `java-floor`, sau đó cutover `r5` trên các gate kế thừa từ R4.

### R6 — C++ có core floor, hoàn tất floor v1

C++ chặn hồi quy trong include graph đã khai, stage test rỗng và NOLINT trần; thiếu compilation database không được giả xanh.

- **Exit:** `cargo xtask release-check r6`. Ma trận đủ bốn hàng. Fixture C++ có include guard để phân biệt cycle graph với compile lỗi: cạnh mới tạo cycle ⇒ `1` kèm cycle path; CTest thu thập zero ở stage bắt buộc và `NOLINT` trần lần lượt ⇒ `1`; ca hợp lệ ⇒ `0`. Compilation database thiếu hoặc không dùng được ở lượt required ⇒ `2`, không fallback sang coverage hẹp rồi báo pass.
- **ID:** kế thừa R5; bind `DEP-001`, `TST-006`, `SUP-001` cho C++; pin invocation theo `CFG-002`. `DEP-008` nếu đo trong audit chỉ là ứng viên ratchet; không thêm blocker hay claim đã bind nếu chưa có binding/fixture.
- **Core floor:** Python, Rust, Java, C++.
- **Kế hoạch:** [R6.S1](plan/R6.S1.md) — nền compilation database/toolchain riêng → activation `cpp-floor` → cutover `r6` trên các nhóm R5; [R6.S2](plan/R6.S2.md) — audit đã ship report-only ngoài aggregate `r6`, không là điều kiện của floor hay của R5 đã đóng và không bind `DEP-008`; [R6.S3](plan/R6.S3.md) — khớp legibility Python với `SUP-001` và đóng R6 bằng receipt mới trên snapshot đã checkpoint.
- **Ranh giới closeout:** audit đã triển khai nhưng vẫn report-only ngoài aggregate; hosted CI vẫn ở R1. Chuẩn hóa CLI docs và pilot coding-agent-stacks opt-in không chặn exit R6 và không đưa orchestration vào core.
- **Sau R6:** không có release tiếp trong horizon v1. Chưa nâng audit thành gate nếu chưa có regression cụ thể, ngưỡng từ ít nhất hai repo độc lập và ratchet thay cho ngưỡng tuyệt đối.

## B. Sprints theo milestone

Đọc theo thứ tự trong từng bảng. **Gate** chặn release; **Cắt được** có thể bỏ khỏi release nếu không đạt, không đổi exit criterion. Gộp binding floor vào sprint adapter của từng ngôn ngữ; gộp plugin mẫu và các ca trust/output vào sprint protocol, không tách thành release theo số artifact.

### R1

| Sprint | Mục tiêu | Deliverable | ID | Chặn release |
|---|---|---|---|---|
| R1.S1 | Dựng nền workspace có thể build và lint thống nhất. | Workspace Cargo ở root: mười crate rỗng đúng `70` §1 (`swe-model`, `swe-registry`, `swe-policy`, `swe-context`, `swe-check`, `swe-adapter`, `swe-verifier`, `swe-app`, `swe-report`, `swe-cli`), `rust-toolchain.toml` pin cả rustfmt/clippy, baseline `cargo fmt --all --check` và `cargo clippy --workspace --all-targets -- -D warnings`, `cargo xtask` tối thiểu, layout `docs/`, `skills/`, `rules/`, `fixtures/`, `plugins/`. | `infra` | Gate |
| R1.S2 | Chứng minh binding đầu phân biệt suppression lách lint, lượt native bị thiếu và sửa thật trên cùng một thay đổi. | `cargo xtask release-check pilot` — ca ba trạng thái của R1 và native RUF100; `rules/SUP-001.toml` và fixture đỏ/xanh đi cùng binding đầu. | `SUP-001` | Gate |
| R1.S3 | Cưỡng chế scope duyệt độc lập bằng binding có thể kiểm và truy vết. | `cargo xtask release-check scope-registry` — kiểm `aw-swe scope init/check`, lifecycle TOML, `aw-swe doctor`, counters và `docs/rules.md` sinh từ registry theo `55`. | `SCP-001` | Gate |
| R1.S4 | Buộc tín hiệu của policy pilot đúng cấp verdict đã công bố. | `cargo xtask release-check pilot-policy` — fixtures kiểm grant shape/reference/expiry, invocation thực dùng tool đã pin và file budget chỉ advisory. | `SUP-002`, `CFG-002`, `DEP-004` | Gate |
| R1.S5 | Đưa verdict pilot đã định hình vào check bắt buộc của repo. | `.github/workflows/aw-swe.yml` — job `aw-swe-gate` là required check của `main` trên PR; dùng baseline fmt/clippy và `cargo xtask release-check r1` gọi chính `aw-swe check --changed` trong fixture, không lặp script gọi lint để ra verdict. | `infra` | Gate |

Main ghi `.swe/scope/<task>.toml` lúc dispatch trước khi worker sửa, ghi base và hash mục plan, xác thực glob; chỉ Main duyệt extension append-only có lý do, không rewrite `allow`. Scope check dùng cả hai vế rename/copy và không bỏ qua config/lock/workflow. Chỉ active khi có fixture đỏ/xanh và binding; đợt pilot chốt đúng năm record ở R1, không điền trước catalog; chỉ có vài `draft` trong sprint đang làm, không vào gate/docs. `SUP-002` ở đây chỉ xác thực dữ liệu: grant không tự được chấp nhận khi reviewer chưa disposition.

CI cache tải Cargo theo OS/arch, Rust pin và `Cargo.lock`; native cache theo runtime + lock chứa pin. Không cache verdict, policy, plugin thực thi hay coverage. Cache miss vẫn cài đúng pin; PR không ghi cache tin cậy của base. Từ R2 job required kiểm cả ma trận; workflow/pin/policy/rule/exception nằm trong protected inputs, runner lấy binding từ base. Chỉ bảo vệ bằng tên job không đủ nếu head sửa được chính workflow.

### R2

| Sprint | Mục tiêu | Deliverable | ID | Chặn release |
|---|---|---|---|---|
| R2.S1 | Ngăn PR tự đổi đầu vào mà gate dùng để phán PR đó. | `cargo xtask release-check protected-inputs` — fixture PR có base/head khác nhau và review consumer cho thay đổi đầu vào. | `CFG-001` | Gate |
| R2.S2 | Đưa Python lên core floor qua một adapter báo đúng coverage của Ruff format/lint, một typed gate và pytest. | `cargo xtask release-check python-floor` — graph import, pytest collection/mapping, suppression và stale `noqa` của Ruff đã pin; fixture env hỏng. | `DEP-001`, `TST-006`, `SUP-001`, `SUP-003` | Gate |
| R2.S3 | Cưỡng chế allow/deny trên graph có topology do repo khai báo. | `cargo xtask release-check edge-policy` — cạnh được phép và cạnh bị cấm, gồm biên crate của chính workspace trên graph dependency từ manifest Cargo. | `DEP-002` | Gate |
| R2.S4 | Cưỡng chế hygiene và budget trên thay đổi mà không phụ thuộc ngôn ngữ. | `cargo xtask release-check change-hygiene` — ca commit budget 800 warn/2000 hard, path tuyệt đối theo form khai báo, secret scanner pin và redact, tracked-path có allow cho artifact được ship. | `SCP-002`, `HYG-001`, `HYG-002`, `HYG-004` | Gate |
| [R2.S5](plan/R2.S5.md) | Buộc schema export đã đăng ký có description ở các field bắt buộc. | `cargo xtask release-check schema-description` — fixture JSON Schema xuất từ Python, gồm ca thiếu description và ca schema ngoài registry không áp rule. | `DOC-005` | Gate |
| [R2.S6](plan/R2.S6.md) | Chứng minh exit R2 bằng một lần chạy nghiệm thu local. | `cargo xtask release-check r2` — gọi các prepared group R2.S1–S5 và hồi quy R1 trên cùng setup; không đổi hosted gate. | Kế thừa R1 và R2.S1–S5 | Gate |

### R3

| Sprint | Mục tiêu | Deliverable | ID | Chặn release |
|---|---|---|---|---|
| [R3.S1](plan/R3.S1.md) | Đưa Rust lên core floor ở đơn vị crate và vùng phụ thuộc bị ảnh hưởng. `done (9/9, batch 36f7f41)` | `cargo xtask release-check rust-floor` — `cargo fmt`, Clippy/rustc, Cargo test, graph import module khai báo, fixture metadata/feature set và `doctor --coverage`. | `DEP-001`, `TST-006`, `SUP-001`, `CFG-002` | Gate |
| [R3.S2](plan/R3.S2.md) | Cưỡng chế seam theo UC đã khai mà không thay quyền duyệt scope. `done (7/7, batch f6b157b + cutover ce7db8c)` | `cargo xtask release-check seam` — bao `aw-swe scope seam derive --uc add-parser-variant --from main..HEAD` và check shared diff, deny/exclude, thiếu seam, nới seam có lý do. | `SCP-004` | Gate |

### R4

| Sprint | Mục tiêu | Deliverable | ID | Chặn release |
|---|---|---|---|---|
| [R4.S1](plan/R4.S1.md) | Cho host cưỡng chế convention riêng qua protocol v1 mà plugin không tự quyết policy, scope hay verdict. | `cargo xtask release-check plugin-v1` — plugin mẫu `plugins/acme-tools/` theo `75`, schema `schema/{context,result}.schema.json`, fixture `aw-swe plugin test` và load manifest/rule/code từ base; host validate output/runs, ghi severity theo policy và không hứa sandbox v1. | `CFG-001` | Gate |
| [R4.S2](plan/R4.S2.md) | Phân phối cùng bản skill với binary để agent biết gọi và đọc gate. | `cargo xtask release-check skills-install` — kiểm `aw-swe skills install` nhúng/offline vào `~/.agents/skills`, `--source` override và `aw-swe skills status` đọc `.aw-swe-skills.json`, trong home fixture. | `infra` | Gate |
| [R4.S3](plan/R4.S3.md) | Viết sáu skill theo trigger để agent kiểm phần quan sát được trước khi chuyển phần phán đoán cho reviewer. | `skills/<id>.md` — đúng sáu file tương ứng; mỗi file có trigger cụ thể và kết thúc bằng `aw-swe check --changed "$base"` (kèm preamble đặt `base`) theo `40` §3; `cargo xtask release-check skills-content` kiểm bundle sau cài, hash khớp và drift khi sửa tay. | `DEP-006`, `DEP-007`, `TST-003`, `TST-005`, `DOC-002`, `DOC-004` (skill, không bind) | Gate |

### R5

| Sprint | Mục tiêu | Deliverable | ID | Chặn release |
|---|---|---|---|---|
| [R5.S1](plan/R5.S1.md) | Đưa Java lên core floor ở bề mặt build và package/slice khai báo. | `cargo xtask release-check java-floor` — formatter đã pin, javac/Error Prone, Maven/Surefire, graph khai báo, suppression và `doctor --coverage`; không dùng ArchUnit để claim file-level. `cargo xtask release-check r5` giữ các gate R4 và thêm nhóm Java. | `DEP-001`, `TST-006`, `SUP-001`, `CFG-002` | Gate |

### R6

| Sprint | Mục tiêu | Deliverable | ID | Chặn release |
|---|---|---|---|---|
| [R6.S1](plan/R6.S1.md) | Đưa C++ lên core floor với coverage phụ thuộc compilation database đã probe. | `cargo xtask release-check cpp-floor` — clang-format, compiler/clang-tidy, CTest, include extraction từ Clang, suppression và `doctor --coverage`; `cargo xtask release-check r6` giữ các nhóm R5 và thêm C++ floor. | `DEP-001`, `TST-006`, `SUP-001`, `CFG-002` | Gate |
| [R6.S2](plan/R6.S2.md) | Đo coupling và change surface mà không biến số đo thành gate. | `aw-swe audit --metrics` — report `Ca`, `Ce`, `I` và fan-in theo module đã khai (`undefined` nếu không có boundary), fan-out theo file và surface theo UC; không findings, counters hay verdict block. | `DEP-002`, `SCP-004` là nguồn dữ liệu; `DEP-008` chỉ là ứng viên | Cắt được |
| [R6.S3](plan/R6.S3.md) | Đóng floor v1 đúng hợp đồng; chuẩn hóa điểm vào CLI cho agent và thí điểm plugin stacks. | Legibility Python và receipt `r6` trên snapshot chốt; CLI index/skill; pilot ba skill và verifier opt-in ngoài aggregate. | `SUP-001`; giữ `SUP-003` riêng; rule plugin không thuộc core | Chỉ floor và receipt chặn R6; docs/pilot có acceptance riêng, mở rộng pack cắt được. |

## Ngoài horizon v1

- **[R7.S1 — Workflow agent first-party](plan/R7.S1.md)** — **closed**: T01–T09 done (T05 Light; T08 qua cycle C2 owner-authorized), checkpoint mỗi task Full; hợp đồng portable, receipt verification native (`aw-swe receipt capture/verify`), bundle một chiều và adapter OMP mỏng theo [quyết định CONS-OMP-FLOW-1](research/85-agent-workflow-decision.md). Repo cutover done; live home cutover vẫn là bước riêng cần owner cho phép. Không mở lại R1–R6 hoặc thay điều kiện nghiệm thu v1.
- **[R8.S1 — Packaging 1.0.0](plan/R8.S1.md)** — **closed**: T01–T04 done; README 84 dòng (nội dung về `docs/guide.md`/`docs/development.md`), `install.ps1` khuyến dùng (cài máy + PATH + alias), `cargo xtask release-package` sinh `aw-swe-cli-1.0.0.zip`, workspace 1.0.0 kèm `aw-swe --version`; released https://github.com/triet4p/awesome-swe/releases/tag/v1.0.0 (Windows x64).
- **[R9.S1 — Schema docs & hợp đồng help](plan/R9.S1.md)** — **closed**: T01–T06 done (T01/T02/T06 Full qua evidence review + checkpoint — T06 land dạng 2-commit stack `be5ddbf`+`c257d42`; T03/T04/T05 Light) — issue #7 đóng ở tầng docs/discovery + 2 thay đổi hành vi đã chốt (5C literal-prefix, 8A uniform lane help); xử lý issue [#7](https://github.com/triet4p/awesome-swe/issues/7) bằng skill bundle mới `aw-swe-schema` publish mọi schema người dùng, `<lane> --help` đồng nhất có nội dung chi tiết trỏ schema references/example plugin, ngoại lệ literal-prefix cho glob `scope init` (5C), và các gate chống drift docs/help/skill ↔ serde structs/USAGE. Không mở lại R1–R8 hay đổi điều kiện nghiệm thu v1.
- **[R10.S1 — Catalog vendoring & load theo applicability](plan/R10.S1.md)** — **closed**: T01–T04 done (T01/T02/T04 Full qua evidence review + checkpoint; T03 Light) — xử lý issue [#11](https://github.com/triet4p/awesome-swe/issues/11) — downstream repo (kể cả Go thuần) không chạy được `check --protected-inputs` vì thiếu `rules/` tại base và không có lệnh vendor catalog nhúng. Sprint gồm: nới `load_bindings` chỉ đòi record khi consumer thật sự chạy với cặp (base, head, request); lane mới `aw-swe catalog init` ghi subset `rules/*.toml` nhúng với `--only`/`--trigger` (mặc định toàn bộ, mẫu Go `--trigger git` = 7 rules) kèm `--force` semantics/conflict report; help + schema reference cho catalog report + guide "dùng check trong repo của bạn"; gate anti-drift cho lane/report mới. Không nhúng fixtures/pins trong sprint đầu, không bump version. Không mở lại R1–R9 hay đổi điều kiện nghiệm thu v1.
- **[R11.S1 — Lock artifact mỏng + gate runner lát cắt hẹp](plan/R11.S1.md)** — **closed**: T01–T04 done (Full qua evidence review + checkpoint — T03/T04 PASS round 2) — xử lý issue [#16](https://github.com/triet4p/awesome-swe/issues/16) (lock `aw-swe.lock` offline: catalog digest trên inventory chính xác + version pin, lock là nguồn pin Ruff duy nhất khi adopt, doctor/check verify, không fetch/binary-digest) và lát cắt đầu của [#14](https://github.com/triet4p/awesome-swe/issues/14) (gate runner opt-in tường minh `check --protected-inputs --gates`, manifest đọc ở base, chạy một lần trên snapshot HEAD, output chặn + scrub tối thiểu, thiếu binary/timeout → incomplete); [#15](https://github.com/triet4p/awesome-swe/issues/15) segmented verdict **defer** — chỉ document quy trình diagnostic `(C..H)` với C tự phê duyệt trong guide. Không bump version/release trong sprint. Không mở lại R1–R10 hay đổi điều kiện nghiệm thu v1.

| ID | Lý do chưa bind |
|---|---|
| `TST-004` | `50` §2 giữ protocol cho regression fix, không auto-revert. Chưa đưa vào gate v1 khi chưa có workflow chỉ định consumer disposition record base/head, lệnh và kết quả fail/pass ở bước review; record chỉ có shape không đủ theo `55` §B.3b. |
| `DOC-001` | `50` §2 chỉ giữ protocol nếu quy trình release thật có consumer dùng record ở PR scope. Roadmap v1 định nghĩa lệnh nghiệm thu, không giả định consumer đó hay lấy sự tồn tại changelog làm verdict. |

## Điều gì sẽ khiến roadmap này sai

| Giả định có thể vỡ | Dấu hiệu nhận ra sớm |
|---|---|
| Gate bổ sung predicate thật thay vì phạt cách viết hợp lệ. | Ca hợp lệ lân cận chỉ xanh sau khi viết code xấu hơn; hoặc fixture thiếu analyzer vẫn xanh. |
| Graph và stage mapping đủ tin cậy để công bố floor theo ngôn ngữ. | Package/crate bị bỏ khỏi requested scope, stage zero collection báo pass hoặc C++ không dựng được DB dùng được trên repo pilot. |
| Gate PR thực sự độc lập với candidate. | Head đổi workflow, pin hoặc code plugin thì verdict đổi mà không xuất hiện `policy-changed` hay yêu cầu review. |
| Protocol nhỏ vẫn đủ diễn đạt convention thật. | Plugin bỏ sót tên trùng ở file không đổi, hoặc chỉ sửa được bằng cách thêm field vocabulary riêng vào schema host. |
| Seam derive phản ánh surface của UC. | Seam chỉ có `**`, hoặc cùng một UC phải nới seam lặp lại cho các reference diff hợp lệ. |
