import Foundation

#if UIKIT_TASKS
import UIKit

@main
final class TasksAppDelegate: UIResponder, UIApplicationDelegate {}

final class TasksSceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(
        _ scene: UIScene, willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: windowScene)
        window.rootViewController = TasksController()
        self.window = window
        window.makeKeyAndVisible()
    }
}

final class TasksController: UIViewController, UITableViewDataSource, UITableViewDelegate {
    private var store = ListStore()
    private let field = UITextField()
    private let table = UITableView()
    private let status = UILabel()
    private var canSave = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        let title = UILabel()
        title.text = "Grocery List"
        title.font = .preferredFont(forTextStyle: .largeTitle)
        field.placeholder = "New item"
        field.accessibilityIdentifier = "new-item"
        field.borderStyle = .roundedRect
        let add = UIButton(type: .system, primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            self.addItem(self.field.text ?? "")
        })
        add.setTitle("Add", for: .normal)
        let quickAdd = UIButton(type: .system, primaryAction: UIAction { [weak self] _ in
            self?.addItem("Coffee filters")
        })
        quickAdd.setTitle("Add coffee filters", for: .normal)
        quickAdd.contentHorizontalAlignment = .leading
        let composer = UIStackView(arrangedSubviews: [field, add])
        composer.spacing = 12
        status.numberOfLines = 0
        table.dataSource = self
        table.delegate = self
        table.register(UITableViewCell.self, forCellReuseIdentifier: "item")
        let layout = UIStackView(arrangedSubviews: [title, composer, quickAdd, status, table])
        layout.axis = .vertical
        layout.spacing = 12
        layout.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(layout)
        let guide = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            layout.topAnchor.constraint(equalTo: guide.topAnchor, constant: 24),
            layout.leadingAnchor.constraint(equalTo: guide.leadingAnchor, constant: 24),
            layout.trailingAnchor.constraint(equalTo: guide.trailingAnchor, constant: -24),
            layout.bottomAnchor.constraint(equalTo: guide.bottomAnchor),
            add.widthAnchor.constraint(greaterThanOrEqualToConstant: 44),
        ])
        do {
            try store.load()
            canSave = true
            status.text = store.items.isEmpty ? "No items yet" : nil
        } catch {
            status.text = "Could not load the list: \(error.localizedDescription)"
        }
        add.isEnabled = canSave
        quickAdd.isEnabled = canSave
    }

    private func addItem(_ title: String) {
        guard canSave else { return }
        do {
            try store.add(title)
            if title == field.text { field.text = nil }
            field.resignFirstResponder()
            if !store.items.isEmpty { status.text = nil }
            table.reloadData()
        } catch {
            status.text = "Could not save the item: \(error.localizedDescription)"
        }
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        store.items.count
    }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "item", for: indexPath)
        let item = store.items[indexPath.row]
        var content = cell.defaultContentConfiguration()
        content.text = item.title
        cell.contentConfiguration = content
        cell.accessoryType = item.completed ? .checkmark : .none
        cell.accessibilityValue = item.completed ? "Completed" : "Open"
        return cell
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        guard canSave else { return }
        do {
            try store.toggle(store.items[indexPath.row].id)
            status.text = nil
            tableView.reloadRows(at: [indexPath], with: .none)
        } catch {
            status.text = "Could not update the item: \(error.localizedDescription)"
        }
    }

    func tableView(
        _ tableView: UITableView, commit editingStyle: UITableViewCell.EditingStyle,
        forRowAt indexPath: IndexPath
    ) {
        guard editingStyle == .delete, canSave else { return }
        do {
            try store.delete(at: IndexSet(integer: indexPath.row))
            status.text = store.items.isEmpty ? "No items yet" : nil
            tableView.deleteRows(at: [indexPath], with: .automatic)
        } catch {
            status.text = "Could not delete the item: \(error.localizedDescription)"
        }
    }
}
#else
import SwiftUI

@main
struct TasksApp: App {
    var body: some Scene {
        WindowGroup { TasksView() }
    }
}

struct TasksView: View {
    @State private var store = ListStore()
    @State private var draft = ""
    @State private var errorMessage: String?
    @State private var canSave = false
    @FocusState private var enteringItem: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Packing List").font(.largeTitle)
            HStack {
                TextField("New item", text: $draft)
                    .textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("new-item")
                    .focused($enteringItem)
                    .onSubmit(addItem)
                Button("Add", action: addItem)
                    .disabled(!canSave || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            Button("Add headlamp") {
                update { try store.add("Headlamp") }
            }
            .disabled(!canSave)
            if let errorMessage {
                Text(errorMessage).foregroundStyle(.red)
            } else if store.items.isEmpty {
                Text("No items yet").foregroundStyle(.secondary)
            }
            List {
                ForEach(store.items) { item in
                    Button {
                        update { try store.toggle(item.id) }
                    } label: {
                        Label(item.title, systemImage: item.completed ? "checkmark.circle.fill" : "circle")
                    }
                    .accessibilityValue(item.completed ? "Completed" : "Open")
                }
                .onDelete { offsets in
                    update { try store.delete(at: offsets) }
                }
            }
            .listStyle(.plain)
        }
        .padding(24)
        .task {
            guard !canSave else { return }
            update {
                try store.load()
                canSave = true
            }
        }
    }

    private func addItem() {
        guard canSave else { return }
        update {
            try store.add(draft)
            draft = ""
            enteringItem = false
        }
    }

    private func update(_ action: () throws -> Void) {
        do {
            try action()
            errorMessage = nil
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
#endif
