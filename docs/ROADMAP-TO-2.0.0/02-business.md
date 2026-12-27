# 02 — Business case: vì sao đáng xây một hệ thống khác với wrapper?

[Chỉ mục](README.md) · [Concept](01-concept.md) · [Vision](03-vision.md)

## 1. Công việc người dùng thực sự cần hoàn thành

Người giao việc muốn nhận lại một thay đổi đáp ứng yêu cầu, có lý do để tin rằng nó không làm hỏng phần liên quan, biết giới hạn của kết quả và không phải làm điều phối viên cho từng tool. Giá trị kinh doanh của aw-swe nằm ở **chi phí để đi từ một yêu cầu đến một thay đổi có thể chấp nhận**, không nằm ở số lần binary được gọi.

Xét một người phát triển điều khiển nhiều coding agent. Việc chạy Pyright không khó. Khó ở chỗ hai agent vừa cùng chạy Pyright trên hai trạng thái khác nhau, agent thứ ba ghép code, sau đó Main phải quyết định chạy lại cái gì. Bỏ hết kết quả cũ thì mất thời gian; tin mọi kết quả cũ thì bỏ sót lỗi tương tác. Mỗi lần thiếu tool hoặc không rõ base, agent còn có thể tốn nhiều lượt đọc schema và thử lại. Đó là phần việc sản phẩm phải nhận thay, chứ không chỉ ghép lệnh.

## 2. Ai hưởng lợi, ai phải trả chi phí?

| Bên liên quan | Thiệt hại hiện tại | Giá trị mong đợi | Chi phí mới cần theo dõi |
|---|---|---|---|
| Người dùng cá nhân điều khiển OMP | Phải nhớ đặt rule/skill, nhắc chạy check và đọc log trung gian | Cài một lần, thấy đúng việc phải quyết định, sửa sớm mà không bị ngắt liên tục | Thời gian setup, độ trễ khởi động, số cảnh báo không hữu ích |
| Người chịu trách nhiệm một task | Mất bối cảnh khi nhận bàn giao; không biết kết quả nào còn dùng được | Biết phạm vi đã xác minh, khoảng trống và kết quả cho cây ghép | Thời gian phân loại scope, tạo snapshot, xử lý sai attribution |
| Maintainer repository | Cùng một quy ước phải lặp trong prompt, skill, CI và cấu hình tool | Nguồn policy được duyệt có thể giải thích; native config vẫn được dùng đúng mục đích | Công bảo trì binding, ngoại lệ, nâng phiên bản tool và kiểm tra drift |
| Reviewer và người nhận rủi ro merge | Đọc lại log dài, khó phân biệt máy đã đo gì với tác giả tự khai gì | Xem bằng chứng có nguồn, diff chưa được xét và câu hỏi cần phán đoán | Thời gian xem các yêu cầu review thừa hoặc sai trọng tâm |
| Người vận hành CI | Lặp công việc giữa local và runner; khó bảo vệ chính sách trước thay đổi tự nới gate | Phép đo có thể tái hiện, đúng base, đúng môi trường; phân biệt vi phạm với hỏng hạ tầng | Phút runner, snapshot, lưu evidence và cô lập executable |
| Nhóm phát triển awesome-swe | Duy trì nhiều schema, plugin, adapter và connector; thay tool dễ chạm nhiều lớp | Một hợp đồng dùng chung, thêm verifier mà không sửa từng runtime | Chi phí compatibility, index/graph, support cache và điều tra quyết định sai |

Không giả định mọi bên cùng tối ưu một đại lượng. Một thay đổi làm agent chờ ít hơn nhưng làm CI phải chạy lại ba lần hoặc tăng số review không cần thiết có thể làm **tổng** chi phí tăng.

## 3. Bằng chứng hiện có và giới hạn suy luận

### 3.1. Có chi phí ngay cả khi không có file phù hợp

Pilot R6.S3/T07 đã đối chứng hai nhánh không khai và có khai plugin draw.io. Đây là số liệu lịch sử từ `artifacts/sprint-R6.S3/T07/eval-report.md` mục *Wall time vòng kiểm* và `interleaved-timing.json` trên máy thử; artifact không phát hành cùng repo. Bảng dưới lưu lại dữ liệu cần thiết để người đọc không phụ thuộc đường dẫn local.

| Ca thử xen kẽ, 5 vòng/ca, median | Không khai plugin | Có khai plugin | Chênh lệch median |
|---|---:|---:|---:|
| Diagram hợp lệ có cạnh qua trang | 2.973,9 ms | 4.427,7 ms | +1.453,8 ms (+48,9%) |
| Ca hợp lệ không đổi `.drawio` | 3.993,4 ms | 5.091,1 ms | +1.097,7 ms (+27,5%) |

Bản debug, fixture trên một máy, hai nhánh chạy xen kẽ; trước mỗi lượt đo lại đưa checkout về đúng head của ca. Một lượt thử trước đó dùng worktree không khớp đã bị loại. Không ngoại suy thành hiệu năng của release, không lấy phần chênh làm số chắc chắn tiết kiệm được. Pilot cho thấy lý do phải tách chi phí cố định của từng lần kích hoạt khỏi công việc theo số file. Plugin draw.io đã chuyển chủ sở hữu theo [quyết định 86](../research/86-cli-connector-skills-decision.md).

Trong [vòng đời plugin của v1](../../crates/swe-app/src/protected_inputs/plugin_lifecycle.rs), sau bước lọc rule có khai báo, engine tìm offered paths, tính expected paths, tạo head view, materialize tree và gọi plugin. Tập offered rỗng không tự ngăn lượt đó. Đây là một điểm cần đo, **không phải** lý do tự ý bỏ mọi plugin rỗng: plugin có thể xác minh bất biến toàn cây hoặc phải báo độ phủ. Phải có hợp đồng áp dụng rõ ràng trước khi tối ưu.

### 3.2. Cùng một exit có thể đòi hỏi hành động rất khác

[Guide v1](../guide.md) cho thấy plain check không có file Python đổi và không xét scope có thể trả `2`; protected check có đường riêng khi không có Python. Thiếu binding ở base, thiếu executable, cấu hình sai và không hỗ trợ phép đo cũng có thể dẫn đến `2`. Bỏ `2` đi sẽ che mất rủi ro. Lặp y nguyên lỗi đó mười lần lại biến lỗi cài đặt thành mười lần gián đoạn.

Giá trị của v2 là chuyển thông tin đến đúng người: developer sửa code khi có vi phạm; maintainer sửa policy khi thiếu binding; người vận hành sửa runner khi thiếu môi trường. Một lần chẩn đoán được giữ cho tới khi nguyên nhân thay đổi. Đến biên có nghĩa vụ, công việc vẫn chưa được xác minh nếu thiếu phép đo.

### 3.3. Chưa biết điều gì?

Chưa có dữ liệu đại diện cho bản release về tỷ lệ chạy trùng, phần trăm exit 2 tránh được, số token tiết kiệm, ảnh hưởng khi nhiều worker ghi đồng thời hay số defect phát hiện muộn. Không thể lấy hai ca plugin để quyết định tần suất tối ưu cho mọi project. [Thiết kế nghiên cứu](12-research-and-metrics.md) quy định cách lấy baseline và so sánh cùng workload.

## 4. Phân biệt giá trị aw-swe với công cụ có sẵn

| Nhu cầu | Công cụ vốn phù hợp | Phần aw-swe nên bổ sung |
|---|---|---|
| Phân tích kiểu, lint, định dạng, chạy test | Pyright, Ruff, Clippy, trình biên dịch, test runner | Chọn đúng tập target, tránh lặp, giữ cấu hình và giải thích giới hạn coverage. Không viết lại type checker. |
| Thực thi tại một sự kiện | Git hook, OMP extension, workflow CI | Liên hệ các sự kiện của cùng thay đổi, giữ nghĩa vụ chưa hoàn thành và quyết định phần cần chạy tiếp. |
| Hiểu ý định và đánh giá trade-off | Agent tác giả, reviewer, người sở hữu nghiệp vụ | Đưa đúng câu hỏi kèm bằng chứng, không thay thẩm quyền phán xét. |
| Chứng minh một nhánh không tự hạ chuẩn | Trusted CI và người duyệt | Phân giải policy tại nguồn được duyệt, liên kết với candidate, báo phần chưa đo. |
| Cải thiện quy trình qua nhiều task | Lead, maintainer | Cho biết loại lỗi nào bị phát hiện trễ, nơi nào tạo việc lặp và rule nào không giúp đổi quyết định. |

Một repository nhỏ chỉ cần format khi lưu có thể làm tốt hơn với formatter hiện hữu. Không ép bật plugin, receipt, CAS hay review nhiều cấp chỉ để tăng tỷ lệ sử dụng aw-swe. Phần chênh phải thể hiện rõ ở dự án có nhiều tool, nhiều lần sửa hoặc nhiều người/agent bàn giao.

## 5. Mô hình chi phí cho một thay đổi được chấp nhận

Tách ba sổ đo thay vì cộng giây CPU vào giây người dùng theo tỷ lệ mặc định:

- **Thời gian chờ thực:** các khoảng người hoặc agent không thể tiếp tục vì chờ kết quả, gộp phần chồng nhau. Một check 20 giây chạy nền trong 30 giây viết code không mặc nhiên làm người dùng chờ 20 giây.
- **Tài nguyên:** CPU, số process, I/O snapshot, phút runner, dung lượng lưu, token tăng thêm do guidance, log, review và lượt sửa. Công việc nền không miễn phí.
- **Chất lượng và việc làm lại:** finding đã xác nhận, chặn nhầm, ca chưa đo, lỗi lọt tới integration hoặc sau merge, thời gian sửa và số task đã phụ thuộc vào lỗi trước khi phát hiện.

Nếu đội có đơn giá, có thể tính tổng chi phí theo cùng cohort: thời gian con người không chồng lặp × đơn giá + tài nguyên thực trả + chi phí khắc phục chưa tính ở hai khoản trên + phần vận hành phân bổ. Tránh tính hai lần token trong gói thuê bao hoặc thời gian sửa đã nằm trong thời gian phát triển. Báo cả số task bỏ dở; chia cho mỗi task hoàn thành mà giấu task bị kẹt sẽ làm sai kết luận.

Ví dụ minh họa: A và B chạy đồng thời hai phép đo 5 giây. Nếu Main phải chờ cả hai ngay từ đầu, phần chờ tối đa trong ví dụ là 5 giây, tổng thời gian hai process là 10 giây. Nếu còn 4 giây làm việc độc lập thì chỉ 1 giây nằm trên đường chờ. Giảm số process và giảm thời gian chờ là hai kết quả khác nhau; không dùng một kết quả để tuyên bố kết quả kia.

## 6. Điều kiện đầu tư, điều kiện bác bỏ

| Giả thuyết giá trị | Dấu hiệu ủng hộ | Nếu trái kỳ vọng |
|---|---|---|
| Tự động hóa giảm gánh nặng vận hành | Ít lượt agent phải chọn lệnh/chẩn đoán thủ công, không tăng số lần bỏ sót nghĩa vụ | Sửa nguồn event hoặc cách giải thích; không chuyển trách nhiệm trở lại prompt dài hơn. |
| Chọn lọc giúp đẩy nhanh vòng sửa | Giảm chờ và công trùng trong khi giữ coverage ở cùng biên | Nếu sai khác kết quả do planner, tắt tối ưu cho verifier liên quan, giữ phép đo gốc. |
| Guidance đúng lúc có ích | Reviewer xác nhận gợi ý dẫn tới sửa hợp lệ hoặc làm rõ quyết định với ít token hơn | Thu hẹp trigger, chuyển sang tra cứu theo yêu cầu hoặc loại hint không có consumer. |
| Kiểm tích hợp phát hiện lỗi sớm hơn cuối sprint | Ít task phụ thuộc lỗi trước khi phát hiện, không biến mọi commit thành full gate | Dịch chuyển **rule cụ thể** tới biên khác; không tăng đồng loạt tần suất hệ thống. |
| Lưu state đáng chi phí | Lợi ích tái dùng lớn hơn chi phí fingerprint, invalidation, ghi và phục hồi | Giữ state nhỏ hơn, loại cache entry không có khả năng tái dùng đáng kể. |

Không đặt mục tiêu doanh thu, giá bán, số rule hay phần trăm pass khi chưa có dữ liệu. Quyết định phát hành cần cả **chứng cứ hiệu quả với người sử dụng** lẫn **chứng cứ không đánh mất hợp đồng kiểm chứng**. Một cải thiện tốc độ do bỏ phần việc bắt buộc là thất bại của sản phẩm.

## 7. Tiêu chí để một đội quyết định chuyển sang v2

Trước khi triển khai rộng, đội chọn một nhóm thay đổi đại diện và thống nhất cách so sánh. Kết quả phải trả lời được bốn câu hỏi độc lập:

1. **Người mới có tự bắt đầu được không?** Từ repo chưa cấu hình, người dùng nhận được feedback hữu ích, nhận ra phần chưa được bảo vệ và xử lý được một lỗi môi trường mà không cần tác giả rule ngồi cạnh.
2. **Đội có bớt việc không?** Tính cả thời gian thiết lập và nâng cấp phân bổ trên số thay đổi được chấp nhận. So phần công tránh được trên dev, agent và reviewer với phần việc tăng ở CI và người vận hành. Nếu chỉ chuyển gánh nặng từ Main sang maintainer thì chưa chứng minh lợi ích.
3. **Đội có biết sớm hơn điều đáng biết không?** Xét các lỗi có ảnh hưởng tới task khác, không chỉ lỗi format. Khi phát hiện một lỗi ở PR, phải lần được vì sao không thể hoặc không nên phát hiện sớm hơn ở bàn giao.
4. **Đội có thể rút lui an toàn không?** Tắt extension hay bỏ cache vẫn phải còn đường kiểm chứng độc lập và truy cập được bằng chứng đã lưu. Không phụ thuộc một agent nhớ cuộc trò chuyện để vận hành hay khôi phục hệ thống.

Nếu giảm thời gian chờ nhưng tăng lỗi lọt, giữ cơ chế mới ở chế độ quan sát cho nhóm trường hợp đó. Nếu độ đúng được giữ nhưng chi phí cài và bảo trì chưa bù được, xác định phần chi phí cố định nào có thể bỏ trước khi đề nghị cả đội chuyển. Báo cáo cần chỉ ra nhóm dự án nào hưởng lợi và nhóm nào chưa có đủ bằng chứng, không áp một kết luận chung cho mọi repo.
