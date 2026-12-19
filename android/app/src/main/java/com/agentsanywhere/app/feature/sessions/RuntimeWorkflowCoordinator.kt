package com.agentsanywhere.app.feature.sessions

/** A runtime or workflow failure with its stable code; the UI translates known codes. */
class RuntimeOperationFailure(val code: String?, message: String) : IllegalStateException(message)

internal class RuntimeWorkflowFailure(val reason: Reason) : IllegalStateException() {
    enum class Reason { TargetChanged, BindingInProgress, CreationMissing, SessionMismatch }
}
