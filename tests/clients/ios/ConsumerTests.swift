import Foundation
import XCTest

final class ConsumerTests: XCTestCase {
    func testTrackerBoundary() throws {
        let actual = try capture()
        let url = try XCTUnwrap(Bundle.module.url(forResource: "expected", withExtension: "json"))
        let reference = try JSONSerialization.jsonObject(with: Data(contentsOf: url))
        let expected = try JSONSerialization.data(withJSONObject: reference, options: [.sortedKeys])
        XCTAssertEqual(String(decoding: actual, as: UTF8.self), String(decoding: expected, as: UTF8.self))
        #if os(macOS)
        if let file = ProcessInfo.processInfo.environment["OPENTP_CAPTURE"] {
            try actual.write(to: URL(fileURLWithPath: file))
        }
        #endif
    }
}
