import PasswordGenerator from "./components/PasswordGenerator";
import VaultPanel from "./components/VaultPanel";
import "./App.css";

function App() {
  return (
    <main className="app">
      <header className="app__header">
        <h1>密码库</h1>
        <p>纯本地密码管理器 —— 数据只保存在这台电脑上，不联网、不上传。</p>
      </header>
      <VaultPanel />
      <PasswordGenerator />
    </main>
  );
}

export default App;
