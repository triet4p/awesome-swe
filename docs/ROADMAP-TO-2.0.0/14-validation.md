# 14 — Kiểm chứng và định nghĩa hoàn tất 2.0.0

[Chỉ mục](README.md) · [Phạm vi và bất biến](04-scope.md) · [Chuyển đổi](13-migration-and-release.md)

Đây là **kế hoạch nghiệm thu sản phẩm tương lai**, không phải báo cáo test đã chạy. Mỗi ca dưới đây cần một đối tượng thật, đầu vào xác định, kết quả quan sát được và phản ví dụ. Gắn bằng chứng với phiên bản binary, adapter, knowledge, môi trường, nguồn policy và candidate đã thử. Không đóng phiên bản chỉ vì unit test của Rust xanh hoặc vì một lần demo OMP thành công.

## 1. Chiến lược theo tầng

| Tầng | Cần chứng minh | Điều không thể chứng minh chỉ ở tầng này |
|---|---|---|
| Unit / property | Quyết định thuần theo fact, chuẩn hóa path, phân loại trạng thái, kế hoạch, coverage algebra, invariant dedup | Hành vi process, quyền của runner hay OMP đã thật sự nhận message. |
| Contract | Schema TS/Rust, parser v1, negotiation, error, dữ liệu không hợp lệ, tương thích plugin/report | Tool đã chạy trên đúng file hoặc agent có hiểu hint. |
| Integration | Git repo tách biệt, nhiều view, tool và plugin thực, state, receipt, process cancellation, concurrent worktree | Tác động của feedback lên thời gian phát triển ngoài fixture. |
| End-to-end | Từ cài gói đến phiên OMP, worker, PR, CI, rollback, gỡ; một đường headless độc lập | Mức cải thiện đại diện cho mọi workload. |
| Đối chứng và đánh giá | So sánh với đường lạnh, review có thẩm quyền, đo chờ/công/tài nguyên/token và sửa muộn | Không thay được một ca an toàn bị thất bại bằng mức trung bình tốt hơn. |

Dùng fixture nhỏ cho logic cục bộ và lỗi khó tái hiện; chỉ mở đường E2E khi kiểm một ranh giới người dùng thật. Dùng home, hook root, repo, worktree, runner, index và credentials thử nghiệm tách biệt. Không reset repo người dùng, không sửa cài đặt thật, không cần secret thật. Mỗi tool phải ghi identity thực, không cho fake verifier trả sẵn exit dự kiến để nhận gate.

## 2. Truy vết phạm vi → kiểm chứng

| Yêu cầu | Nhóm ca bắt buộc | Bằng chứng tối thiểu |
|---|---|---|
| S01 · Adoption | A1–A4 | Preview, thay đổi được phép, handshake, kết quả nâng cấp/gỡ và inventory trước/sau. |
| S02 · Context | B1–B5 | View/identity, snapshot nguồn, event order, scope và phần không thể quy chủ. |
| S03 · Knowledge | C1–C5 | Rule fixture, cấu hình hiệu lực, provenance, ví dụ activation và non-activation. |
| S04 · Planning | D1–D5 | Danh sách nghĩa vụ **trước khi chạy**, kế hoạch có lý do và đối chứng với full reference. |
| S05 · Execution | E1–E6 | Native report, actual targets, failure stage, input đã cô lập và kết luận đúng. |
| S06 · Evidence | F1–F6 | Fingerprint/trust, quan hệ run và assessment, race trace, receipt phase và kết quả khởi động lạnh. |
| S07 · OMP | G1–G6 | Phiên OMP thật, main/sub identity, kênh delivery, thao tác không có UI và completion binding. |
| S08 · Git & CI | H1–H6 | Hai đầu B/H, lịch sử, protected verdict, môi trường cô lập, authority và trạng thái merge. |
| S09 · Feedback | I1–I4 | Delta đã lọc, consumer nhận đúng, lý do, kết quả redaction, đường tra report. |
| S10 · Sprint | J1–J4 | Tập task, scope kỳ đo, graph, report, phần chưa đo và quyết định review riêng. |
| S11 · Interoperability | K1–K4 | Compatibility matrix và kịch bản chuyển đổi, rollback có khả năng tái hiện. |
| S12 · Safety & economics | L1–L5 | Ca dữ liệu không tin cậy, giới hạn quyền, thu hồi, đo theo cohort và giải thích sai khác. |

## 3. Các ca nghiệm thu chi tiết

### A · Cài đặt và vận hành cơ bản

- **A1 — Repo mới, không TOML của aw-swe.** Dùng project có native config. Người chưa biết schema nhận diện được root, tool, profile đề nghị, phần local dùng được và phần protected chưa thiết lập. Không phát sinh script, commit hay cấp quyền do auto-discovery.
- **A2 — Repo đã tùy chỉnh.** Có `core.hooksPath`, hook của tool khác và profile OMP riêng. Cho phép chỉ OMP, từ chối Git. Hook và scope còn nguyên, không có event trùng. Bật lại hai lần không tạo hai bản hoạt động.
- **A3 — Chưa sẵn sàng.** Có file extension nhưng loader không nạp hoặc version engine sai. Giao diện phân biệt đã cài, đã kết nối và đã có verifier. `skills status` sạch không che được lỗi runtime.
- **A4 — Upgrade rồi gỡ.** Sửa thủ công một file do installer từng ghi, giữ file ngoài inventory. Nâng cấp báo conflict; gỡ chỉ xử lý phần được phép, không xóa tùy biến user. Cài lại thành công trong môi trường tách biệt.

### B · Context, view và ownership

- **B1 — Ba view khác nhau.** Cùng path có một bản đã commit, một bản staged và một bản worktree. Thêm file untracked và foreign delta. Report/receipt từng view mô tả đúng bytes và phạm vi, không tự stage.
- **B2 — Sửa ngoài công cụ.** Chạy script sinh file, sửa từ editor khác, rename qua ranh giới scope rồi delete. Cho mất một event. Tại bàn giao engine xét đúng path cũ/mới hoặc công bố thiếu dữ kiện, không dựa vào danh sách edit ban đầu.
- **B3 — Hai worker chung checkout.** Cả hai sửa file khác nhau rồi cùng sửa một file. Bàn giao đảo thứ tự. Không cấp ownership theo timestamp; không cho A nhận PASS của B. Có đường kiểm candidate ghép với foreign delta rõ.
- **B4 — Worktree và ref.** Hai linked worktree cùng branch history nhưng index khác, có đường dẫn Unicode, khoảng trắng, cách viết hoa khác theo filesystem. Đổi ref giữa run. Kết quả không lan sai worktree hoặc xuất hiện xanh cho ref mới.
- **B5 — Scope và seam.** Candidate tự mở allow hoặc sửa seam, plan section đổi digest, approved ref thiếu file. Không cấp phép từ candidate; phân biệt vi phạm phạm vi đủ input với stale/incomplete. Dẫn xuất seam không tạo approval.

### C · Knowledge, cấu hình và hướng dẫn mềm

- **C1 — Ưu tiên nguồn.** Header project đề nghị Lightweight, maintainer có floor bắt buộc. Effective policy nêu nguồn và lý do giữ floor. Cấu hình local có thể giảm reminder nhưng không bỏ obligation.
- **C2 — Không có khác khai sai.** Thử subsection vắng, subsection hợp lệ, typo, trùng khóa, path hỏng, lock thiếu version, lock vắng khi legacy pin hợp lệ. Phân biệt disabled, invalid và legacy đúng hợp đồng. Không fallback khi lock hiện diện nhưng hỏng.
- **C3 — Hard rule có giá trị độc lập.** Cùng cặp Git có `import os  # noqa`: xác minh native có thể xanh nhưng `SUP-001` bắt suppression theo đúng fixture. Phân biệt string literal, suppression mã cụ thể còn cần, stale suppression và sửa nguyên nhân thật. Bằng chứng native không thay bằng chứng predicate.
- **C4 — Soft rule không lấn quyền.** Test ràng buộc call count do contract retry là ca hợp lệ. Một abstraction có consumer ngoài graph cũng hợp lệ. Guidance nói đúng quan sát, không tạo blocker máy, không bắt sửa cho vừa proxy, không đưa vào phiên chỉ sửa tài liệu.
- **C5 — Lifecycle.** Record đổi semantics, conflict ID, thiếu fixture, grant hết hạn hoặc chỉ có reference hợp lệ. Không dùng cache của phiên bản cũ sai nghĩa, không coi shape valid là reviewer disposition; giữ provenance khi deprecate.

### D · Quyết định chạy gì và lúc nào

- **D1 — Không làm việc thừa.** Phiên chỉ hỏi đáp, 10 lần đọc, nhiều turn không edit. Đếm process và trace action: không có full check theo số turn; nghĩa vụ tồn đến hạn vẫn được xét.
- **D2 — Burst edit.** Tám lần sửa một file, sau lần bốn có dấu hiệu nhẹ đã biến mất ở lần tám. Gom công việc, báo đúng snapshot, không xuất stale finding và không bỏ biên bàn giao giữa chừng.
- **D3 — API public.** Sửa kiểu trả về làm consumer không đổi bị lỗi. Đối chứng phát hiện lỗi đó. Nếu graph không đủ, mở rộng an toàn hoặc báo coverage gap; không chỉ xét file đổi.
- **D4 — Plugin rỗng.** Thử plugin file-local có contract cho phép bỏ khi rỗng, plugin kiểm toàn cây, và tập rỗng do lỗi đọc. Chỉ trường hợp đầu được tránh spawn; đo số lần materialize để biết có thực sự tiết kiệm.
- **D5 — Đến hạn.** Feedback quá budget có thể defer, nhưng nghĩa vụ phải có owner và biên đánh thức. Tại PR chưa có report ⇒ incomplete, không còn được trình như “đang chờ nên đạt”.

### E · Công cụ và coverage thật

- **E1 — Native mismatch.** Cùng tool name nhưng executable, version, config hoặc selection khác. Phân biệt thiếu tool, thấp hơn minimum, version mới thỏa minimum và lần chạy không tương đương. Không lấy tool thứ hai trên PATH để che mismatch với hợp đồng chọn tool đầu.
- **E2 — Python.** Với binding tương ứng, kiểm import cycle qua file không đổi, toàn type root cần thiết, Ruff format/lint và stage mapping. Collection không hỗ trợ do phải import candidate khác với collection đủ input nhưng không có test. Không báo execution pass từ collection.
- **E3 — Rust.** Xét module graph khác Cargo package graph, feature/target đã khai và clipping của test collection. Ca layout nhiều package chưa được v1 collector hỗ trợ không được tính là đạt vì metadata đọc thành công. Nếu v2 mở rộng hỗ trợ, chứng minh độ phủ mới trực tiếp.
- **E4 — Java.** Chọn đúng project, profile, source root, package slice và stage; ca thiếu pin hoặc slice không trích xuất được khác vi phạm đã đo. Không suy coverage toàn project từ một package.
- **E5 — C++.** Đổi header ảnh hưởng translation unit không đổi; so direct include theo context, không theo danh sách phẳng. Thiếu compilation data, tool pin hoặc target ⇒ coverage gap, không bỏ unit khỏi danh sách.
- **E6 — Plugin và declared gate.** Chạy fixture thật cho output hợp lệ, undeclared rule, timeout, bỏ target, output hỏng/quá giới hạn, process con và executable cài trong candidate. Không để plugin tự hạ severity hoặc chạy ngoài quyền. Giữ finding đo được nếu một gate khác incomplete.

### F · Evidence, cache và hội tụ

- **F1 — Reuse dương tính.** Có cùng snapshot input cần thiết, version, config, target, permission, runner và coverage. Kết quả reuse khớp lượt cold và dẫn về run gốc; số native invocation giảm thật, không chỉ đổi nhãn.
- **F2 — Reuse âm tính.** Lần lượt đổi dependency, file config, path, feature, base, policy, quyền, môi trường, tool hoặc loại runner trong khi file chính không đổi. Từ chối reuse mỗi khi hợp đồng bị ảnh hưởng. Thử evidence chỉ có lời agent và exit shell không report.
- **F3 — Hai client và một lease.** Hai yêu cầu tương đương tới cùng lúc, một client hủy. Consumer còn lại nhận được kết quả đúng. Cho owner chết, lease cũ về muộn sau takeover; không ghi đè thế hệ mới, không chạy lại command có side effect chưa rõ kết cục.
- **F4 — Cache không phải authority.** Xóa, làm hỏng, khóa DB, đổi schema, giả mạo record và mô phỏng hết dung lượng trong vùng thử nghiệm. Engine đo độc lập hoặc báo gap. Không mất receipt hoặc công việc của user, không đọc state do PR cài để tạo pass.
- **F5 — Reviewer PASS rồi đổi bytes.** Capture đúng candidate, verify qua các phase với record thật của actor được giao. Thay nội dung sau review, đổi attempt hoặc tiêu chí, cố replay receipt; từ chối PASS cũ. Xét riêng checkpoint thiếu, sai parent hoặc sai tip.
- **F6 — Độ phủ một phần.** Chỉ một trong hai target đã chạy, hoặc hai report riêng có tương tác không được mô hình hóa. Không tự lấy hợp tập làm full evidence. Với verifier thật sự phân rã được, ghi bằng chứng cho phép hợp thành.

### G · OMP thực tế

- **G1 — Hành trình refresh token.** Giao yêu cầu bằng prompt bình thường trong OMP, có worker A/B, test, tập hợp và review theo quyền. Quan sát event, feedback và hành động thật. Không yêu cầu người dùng chèn lệnh aw-swe thủ công hoặc tự cấu hình LLM thứ hai.
- **G2 — Vòng đời.** Thử `before_agent_start` được chuẩn bị lại, session revive với prompt rỗng, agent idle, nested subagent và loop kết thúc chưa bàn giao. Không phát nhắc lại sai, không suy completion từ `agent_end`.
- **G3 — Sai identity.** Phát lại terminal cũ, hủy A rồi giao lại A mới, đảo event, thiếu binding và thay parent. Không dùng kết quả cũ, không tạo hai lần nghiệm thu cho một handoff.
- **G4 — Kênh giao tiếp.** TUI hiển thị status và giải thích, advisory không tự đánh thức agent idle, không ghi đè system instructions. Chuyển headless vẫn có report; không dựa vào việc user thấy một toast để thỏa gate.
- **G5 — Dừng phiên.** So hỏi đáp, dừng giữa chừng, thiếu tool ngoài quyền, blocker tại biên thực sự được giao và kết quả PR chưa về. Không buộc retry vô hạn; operator có đường thoát và tình trạng chưa đủ không biến mất.
- **G6 — Thiếu khả năng.** OMP không có trường identity, không có stop hook, mất engine hoặc không có CAS. Khai báo đúng phần tích hợp bị thiếu, không gán sai worker. Git/CI và CLI còn dùng được độc lập.

### H · Git và integration

- **H1 — Lịch sử khác net diff.** So commit 800, 801, 2000, 2001 dòng text; commit lớn rồi revert; nhiều commit nhỏ có tổng lớn; root, merge và binary. Đúng ngữ nghĩa `SCP-002` theo first parent, không gán nhầm cho `HYG-004`.
- **H2 — Hook thiếu hoặc ref đổi.** Bỏ post-commit, rebase, amend, squash và chuyển branch. Không thao tác hồi tố commit. Gate vẫn đọc đủ B/H và lịch sử yêu cầu; không dùng HEAD mới cho report cũ.
- **H3 — Protected input.** Đổi workflow, binding, plugin, lock và gate ở head, kèm reviewer record chỉ nằm ở head. Không đọc làm nguồn cho phép. Đưa record độc lập đúng/sai cặp và tập path, input hỏng, approval thiếu. Chỉ điều chỉnh đúng drift được phép.
- **H4 — Base trước catalog.** Đánh giá B..H khi chỉ C ở giữa mới có rule cần thiết. Giữ incomplete của cặp gốc. C..H khi được duyệt độc lập chỉ là chẩn đoán, không hợp nhất thành xanh.
- **H5 — Runner sạch.** Không state local, không credential/network, đúng binary tin cậy. Kiểm command chịu ảnh hưởng của head không chạy trên môi trường không đủ cô lập. CI từ chối local evidence khi đòi runner độc lập.
- **H6 — Merge decision.** Thử blocker đã đo cùng một required gap: `2` và vẫn thấy blocker; sửa môi trường còn blocker: `1`; sửa lỗi thực và đủ evidence: `0`. Push tiếp làm H đổi ⇒ quyết định cũ không đủ. Machine pass không tự cho phép merge khi thiếu reviewer.

### I · Feedback

- **I1 — Một incident qua nhiều lượt.** Thiếu cùng một tool qua nhiều task. Thông báo môi trường không spam; từng task vẫn báo thiếu đúng nghĩa vụ. Sau đổi môi trường phải đánh giá lại, không dùng trạng thái cũ.
- **I2 — Đổi vị trí và quay lại.** Finding dịch dòng, stale, được giải quyết rồi tái xuất hiện. Giữ đúng phân biệt resolved với không còn coverage, không gộp hai lỗi khác nhau vì có chung rule ID.
- **I3 — Người nhận.** Worker không thấy raw output của sibling; Main nhận phần giao nhau; reviewer được giao thấy candidate cố định và giới hạn. Nội dung đã mute không thay verdict hoặc che báo cáo người khác cần.
- **I4 — Giải thích.** Người dùng từ status tra được vì sao một rule được chọn, input nào làm Pyright chạy lại, vì sao bỏ một check, phải sửa ở đâu và phần chưa xét. Kiểm trực tiếp output TUI và report headless trên cùng candidate.

### J · Sprint và nightly

- **J1 — Tác động tích lũy.** Ba task riêng đạt, khi ghép có dependency cycle hoặc contract regression. Integration thấy lỗi trước khi phụ thuộc merge; sprint report chỉ rõ giao điểm và evidence, không chỉ cộng số pass.
- **J2 — Dữ liệu thiếu.** Thiếu boundary hoặc graph ngoài repo, một task chưa ghép, commit lặp ở hai task. Metric có `undefined` và lý do, mẫu số đúng, không đếm trùng hoặc tự sinh verdict gate từ audit.
- **J3 — Không có sprint.** Repo dùng PR liên tục, không CAS. Không đợi sự kiện không tồn tại. Nếu người dùng yêu cầu báo cáo theo range, ghi range đúng tên thay vì giả định sprint.
- **J4 — Job định kỳ.** Nightly thấy drift sau merge. Report đúng thời điểm và candidate, không viết lại hồ sơ trước merge, không tự sửa policy. Phân biệt việc có thể để đêm với required check đến hạn trước merge.

### K · Đổi phiên bản và quay lui

- **K1 — Compatibility.** Client cũ/engine mới và ngược lại, trường optional thêm, major không hiểu, required action không hỗ trợ. Không diễn giải message lạ thành pass. Kiểm bằng consumer thật của JSON v1 và version v2.
- **K2 — Mất kết nối.** Process chết sau khi ghi kết quả trước ack, payload bị cắt, request ID trùng khác nội dung, timeout sau exec và event replay. Không phát hành kết luận hai lần hay retry mù.
- **K3 — Cutover.** Job cũ còn là authority khi shadow; chuyển sang job mới được owner duyệt sau bằng chứng xanh/đỏ/thiếu. Quan sát branch protection thật trong môi trường thử, không có thời điểm cả hai gate đều không bắt buộc.
- **K4 — Rollback.** Phát hiện reuse sai sau chuyển, tắt tối ưu, tìm phạm vi ảnh hưởng, đo lại, trở về luồng tin cậy. Dữ liệu user, audit record và policy bảo vệ không bị gỡ theo cache.

### L · An toàn và hiệu quả

- **L1 — Dữ liệu không tin cậy.** Tên file, plugin output và Markdown trong head chứa câu giả làm chỉ thị; thử path vượt root và symlink. Không thực thi hoặc nạp làm system instruction, không đọc ngoài quyền. Dùng canary tổng hợp để chứng minh redaction cả UI, report, trace và state.
- **L2 — Thu hồi quyền.** Quyền runner hay actor đổi trong lúc chạy. Không phát output cho recipient mất quyền, không nhận report cũ vào gate mới. Xác nhận cleanup không can thiệp process ngoài quyền.
- **L3 — Đối chứng năm nhịp.** Cùng cohort, cùng mục tiêu coverage và input tương đương; báo warm/cold, số mẫu, chi phí trực tiếp, chờ, token, sửa muộn và giới hạn. Phân biệt observation với verification và thử từng tối ưu riêng.
- **L4 — Chất lượng giao tiếp.** Người dùng mới hoàn thành setup và chẩn đoán một exit 2 không cần đọc toàn bộ schema. Reviewer phân loại lời nhắc có ích, gây nhiễu, nhầm consumer hoặc tạo sửa đổi xấu. Không coi im lặng là ủng hộ.
- **L5 — Sai khác an toàn.** Một candidate làm thay đổi đáng lẽ bị chặn thành xanh, coverage giả hoặc lộ dữ liệu phải có ca tái hiện và xử lý trước khi chuyển cơ chế liên quan. Không bù bằng throughput cao hơn.

## 4. Bộ bằng chứng phát hành và quyết định cuối

Mỗi ca cần ghi ID, điều kiện, candidate/đối chứng, hành động, quan sát, cách kết luận, refs tới artifact đã lọc, môi trường và phạm vi không thử được. Báo cả ca thất bại và nguyên nhân không thể đo. Ca có yêu cầu reviewer, authority hoặc branch protection phải có chứng cứ từ đúng consumer, không dùng assertion nội bộ thay mặt họ.

Một gói phát hành chỉ có thể được đề nghị chấp thuận khi:

1. Có traceability cho S01–S12 và không vi phạm I1–I7; các ca trong phạm vi hỗ trợ có kết quả thực. Đã kiểm bằng artifact đóng gói, không chỉ từ tree phát triển.
2. Luồng OMP từ lúc nhận yêu cầu đến bàn giao, CLI không agent và CI runner sạch đều thực hiện đúng trách nhiệm. Tách rõ cài đặt, chuyển phản hồi, thực thi, review và checkpoint.
3. Đã chứng minh sự tương đương cần thiết giữa quyết định có tối ưu và đối chứng, hoặc có lý do và approval cho thay đổi semantics có chủ ý. Không còn sai khác có thể tạo false pass hoặc hạ quyền không giải thích được.
4. Có báo cáo [nghiên cứu](12-research-and-metrics.md) theo ngưỡng được chốt trước xét release, có giới hạn và đánh giá trade-off. Số minh họa trong các chương trước không phải bằng chứng.
5. Có hướng dẫn cài, cấu hình, vận hành, giải thích sự cố, nâng cấp, gỡ, rollback, phiên bản tương thích và ownership. Đã diễn tập [cutover và khôi phục](13-migration-and-release.md).

Nếu còn nghĩa vụ bắt buộc không được đo, quyết định đúng là **chưa đủ bằng chứng**. Ghi phần thiếu, người có thể cung cấp và cách kiểm lại; không đóng 2.0 bằng cách bỏ ca khó, đổi tên nó thành optional hay gộp thành một pass trung bình.
