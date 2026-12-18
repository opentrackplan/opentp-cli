import Foundation
@testable import SnowplowTracker
import SelfClient
import StructuredClient
import ConvertClient
import GenericClient
import BareClient
import LimitsClient

private func record(_ event: Event) -> [String: Any] {
    var result = [String: Any]()
    if let hit = event as? SelfDescribing {
        result["event"] = ["schema": hit.schema, "data": hit.payload] as [String: Any]
    } else if let hit = event as? Structured {
        result["category"] = hit.category
        result["action"] = hit.action
        result["label"] = hit.label
        result["property"] = hit.property
        result["value"] = hit.value
    } else {
        preconditionFailure("Unexpected event")
    }
    if !event.entities.isEmpty {
        result["context"] = event.entities.map { ["schema": $0.schema, "data": $0.data] as [String: Any] }
    }
    return result
}

func capture() throws -> Data {
    var calls: [String: [[String: Any]]] = ["self": [], "structured": [], "generic": []]
    var locale: String? = "en"
    var reads = 0
    let first = SelfClient.Analytics(send: { calls["self"]?.append(record($0)) }) {
        reads += 1
        return .init(locale: locale)
    }
    let second = StructuredClient.Analytics(send: { calls["structured"]?.append(record($0)) }) {
        reads += 1
        return .init(locale: locale)
    }
    let generic = GenericClient.Analytics(send: { key, data in
        calls["generic"]?.append(["key": key, "payload": data])
    }) {
        reads += 1
        return .init(locale: locale)
    }
    precondition(first.auth.login(authMethod: .email, experimentGroup: "blue"))
    precondition(second.auth.login(authMethod: .email, experimentGroup: "blue"))
    precondition(generic.auth.login(authMethod: .email, experimentGroup: "blue"))
    locale = nil
    precondition(first.auth.login(authMethod: .phone))
    precondition(second.auth.login(authMethod: .phone))
    precondition(generic.auth.login(authMethod: .phone))
    precondition(first.onboarding.stepView(stepIndex: 0, isTrial: false, methods: [.google, .email]))
    precondition(second.onboarding.stepView(stepIndex: 0, isTrial: false, methods: [.google, .email]))
    precondition(generic.onboarding.stepView(stepIndex: 0, isTrial: false, methods: [.google, .email]))
    precondition(reads == 9)
    calls["conversion"] = []
    let converted = ConvertClient.Analytics(send: { calls["conversion"]?.append(record($0)) })
    precondition(converted.auth.login(authMethod: .email, experimentGroup: "12.5"))
    precondition(!converted.auth.login(authMethod: .email, experimentGroup: "n/a"))
    precondition(converted.onboarding.stepView(stepIndex: 0, isTrial: false, methods: [.phone, .email]))
    var values = [String]()
    let large = LimitsClient.Analytics(send: { key, payload in
        if key == "auth::login", let method = payload["auth_method"] as? String {
            values.append(method)
        } else if key == "onboarding::step_view", let methods = payload["methods"] as? [String] {
            values.append(contentsOf: methods)
        }
    })
    precondition(large.auth.login(authMethod: .email))
    precondition(large.auth.login(authMethod: .method_4095))
    precondition(large.auth.login(authMethod: .method_4096))
    precondition(large.onboarding.stepView(stepIndex: 1, methods: [.method_4096, .email]))
    precondition(values == ["email", "method_4095", "method_4096", "method_4096", "email"])
    var examples = [[String: Any]]()
    do {
        let analytics = SelfClient.Analytics(send: { examples.append(record($0)) })
        // Insert tracker calls
    }
    do {
        let analytics = BareClient.Analytics(send: { key, payload in
            examples.append(["key": key, "payload": payload])
        })
        // Insert unbound calls
        precondition(!analytics.draft(amount: .nan))
        precondition(!analytics.draft(rates: [.infinity]))
    }
    calls["snippets"] = examples
    return try JSONSerialization.data(withJSONObject: calls, options: [.sortedKeys])
}
