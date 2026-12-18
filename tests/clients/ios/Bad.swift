import GenericClient
import WebClient

func invalid(_ client: GenericClient.Analytics, _ web: WebClient.Analytics) {
    client.auth.login()
    client.auth.login(authMethod: .sms)
    client.auth.login(authMethod: "phone")
    client.auth.login(authMethod: .email, eventName: "login")
    client.onboarding.stepView(stepIndex: 1, methods: [123])
    web.onboarding.stepView(stepIndex: 1)
}
