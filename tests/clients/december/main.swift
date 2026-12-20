import Foundation
import Orchard

copied()

var hits: [(String, [String: Any])] = []
let analytics = Analytics { hits.append(($0, $1)) }
let method = Analytics.Types.AuthMethod.google
precondition(analytics.auth.login(authMethod: method))
precondition(analytics.auth.signup(authMethod: method))
precondition(analytics.auth.social(authMethod: .apple))
precondition(hits.map { $0.0 } == ["auth::login", "auth::signup", "auth::social"])
precondition(hits.map { $0.1["auth_method"] as? String } == ["google", "google", "apple"])
precondition(hits.map { $0.1["event_name"] as? String } == ["login", "sign_up", "social_login"])
precondition(analytics.checkout.purchase(transactionId: "T1", amount: 25, currency: .uSD, items: [
    .init(productId: "P42", price: 10, quantity: 2, variant: "M"),
    .init(productId: "P43", price: 5, quantity: 1)
]))
let expected = try JSONSerialization.jsonObject(with: Data(#"""
{"application_id":"shop","event_name":"purchase","transaction_id":"T1","amount":25,"currency":"USD",
 "items":[{"product_id":"P42","price":10,"quantity":2,"variant":"M"},{"product_id":"P43","price":5,"quantity":1}]}
"""#.utf8)) as! NSDictionary
precondition(expected.isEqual(to: hits.last!.1))
precondition(!analytics.checkout.purchase(transactionId: "T2", amount: 0, currency: .uSD, items: [
    .init(productId: "P", price: .infinity, quantity: 1)
]))
precondition(hits.count == 4)
precondition(analytics.profile.save())
precondition(hits.last!.1["preferences"] == nil)
precondition(analytics.profile.save(preferences: .init(locale: "en", tags: [])))
precondition((hits.last!.1["preferences"] as! NSDictionary).isEqual(to: ["locale": "en", "tags": []]))
