import GenericClient
import WebClient
import LimitsClient
func invalid(_ client: GenericClient.Analytics, _ web: WebClient.Analytics, _ large: LimitsClient.Analytics) {
    client.auth.login()
    client.auth.login(authMethod: .sms)
    client.auth.login(authMethod: "phone")
    client.auth.login(authMethod: .email, eventName: "login")
    client.onboarding.stepView(stepIndex: 1, methods: [123])
    web.onboarding.stepView(stepIndex: 1)
    large.auth.login(authMethod: LimitsClient.Analytics.OnboardingStepView.Methods.email)
}
