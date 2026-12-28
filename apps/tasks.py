"""To-do list: a Tiriva app in plain Python, without any library."""
import json
import os
import sys

TEXTS = {
    "pt": {
        "Tasks": "Tarefas",
        "Write a Tiriva app": "Escrever um app para o Tiriva",
        "New task (Enter adds it):": "Nova tarefa (Enter adiciona):",
        "Clear done": "Limpar feitas",
    },
    "es": {
        "Tasks": "Tareas",
        "Write a Tiriva app": "Escribir una aplicación para Tiriva",
        "New task (Enter adds it):": "Nueva tarea (Enter la agrega):",
        "Clear done": "Borrar hechas",
    },
}
# The desktop tells every app which language to use, such as "pt-BR".
language = os.environ.get("TIRIVA_LANG", "en").split("-")[0]


def tr(text):
    return TEXTS.get(language, {}).get(text, text)


tasks = [[tr("Write a Tiriva app"), False]]
added = 0  # changes with every new task, so the text field starts over empty


def send(**msg):
    print(json.dumps(msg), flush=True)


def show():
    items = [("[x] " if done else "[ ] ") + name for name, done in tasks]
    send(type="view", body=[
        {"w": "text", "text": tr("New task (Enter adds it):")},
        {"w": "input", "id": "new", "key": str(added)},
        {"w": "list", "id": "tasks", "items": items},
        {"w": "buttons", "items": [{"id": "clear", "label": tr("Clear done")}]},
    ])


send(type="window", title=tr("Tasks"), width=44, height=12)
show()

for line in sys.stdin:
    event = json.loads(line)
    if event["type"] == "close":
        break
    if event["type"] == "submit" and event["value"].strip():
        tasks.append([event["value"].strip(), False])
        added += 1
    elif event["type"] == "activate":
        tasks[event["index"]][1] ^= True
    elif event["type"] == "button":
        tasks = [t for t in tasks if not t[1]]
    else:
        continue
    show()
