import Foundation
import OrchardClient
import XCTest

final class FirebaseTests: XCTestCase {
    // The real SDK initializer is required for this build. Never initialize it.
    func production() -> OrchardClient.Analytics { OrchardClient.Analytics() }

    func testFirebaseDelivery() throws {
        var hits: [(String, [String: Any])] = []
        let api = OrchardClient.Analytics { hits.append(($0, $1)) }
        let method = OrchardClient.Analytics.Types.AuthMethod.google
        XCTAssertTrue(api.auth.login(authMethod: method))
        XCTAssertTrue(api.auth.signup(authMethod: method))
        XCTAssertEqual(hits.map { $0.0 }, ["login", "sign_up"])
        XCTAssertTrue(hits.allSatisfy { $0.1["method"] as? String == "google" && $0.1.count == 2 })
        typealias Product = OrchardClient.Analytics.Types.Product
        func purchase(_ items: [Product], _ id: String = "T1", _ value: Double = 25) -> Bool {
            api.checkout.purchase(transactionId: id, amount: value, currency: .uSD, items: items)
        }
        let p = Product(productId: "P42", price: 10, quantity: 2, variant: "M")
        let q = Product(productId: "P43", price: 5, quantity: 1)
        XCTAssertTrue(purchase([p, q]))
        let hit = try XCTUnwrap(hits.last)
        let actual: [String: Any] = ["method": "logEvent", "args": [hit.0, hit.1] as [Any]]
        let url = try XCTUnwrap(Bundle.module.url(forResource: "expected", withExtension: "json"))
        let expected = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! NSDictionary
        XCTAssertTrue(expected.isEqual(to: actual))
        XCTAssertTrue(purchase(Array(repeating: q, count: 200), "T2", 0))
        XCTAssertFalse(purchase(Array(repeating: q, count: 201)))
        XCTAssertFalse(purchase([]))
        XCTAssertFalse(purchase([q], ""))
        XCTAssertFalse(purchase([.init(productId: "", price: 0, quantity: 1)]))
        XCTAssertFalse(purchase([.init(productId: "P", price: .infinity, quantity: 1)]))
        XCTAssertEqual(hits.count, 4)
    }
}
