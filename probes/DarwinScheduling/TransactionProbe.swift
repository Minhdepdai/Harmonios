import Dispatch
import Foundation
import QuartzCore

func emit(_ event: String, _ detail: String = "") {
    let suffix = detail.isEmpty ? "" : ",\"detail\":\"\(detail)\""
    print("SCHEDULING_PROBE_JSON {\"mode\":\"transaction\",\"event\":\"\(event)\"\(suffix)}")
    fflush(stdout)
}

emit("commit-before")
CATransaction.begin()
CATransaction.setCompletionBlock {
    emit("caTransactionCompletion")
    DispatchQueue.main.async {
        emit("caTransactionCompletionAsync")
        emit("pass")
        exit(0)
    }
}
CATransaction.commit()
emit("commit-after")
emit("dispatch-main-entry")
dispatchMain()
