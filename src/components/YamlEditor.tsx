// 代码编辑器（CodeMirror 6，按需加载），支持 YAML 与 JavaScript

import CodeMirror from '@uiw/react-codemirror';
import { yaml } from '@codemirror/lang-yaml';
import { javascript } from '@codemirror/lang-javascript';
import { useEffect, useState } from 'react';

export default function YamlEditor({ value, onChange, readOnly, language = 'yaml' }: { value: string; onChange?: (v: string) => void; readOnly?: boolean; language?: 'yaml' | 'javascript' }) {
  const [dark, setDark] = useState(() => document.documentElement.classList.contains('dark'));
  useEffect(() => {
    const ob = new MutationObserver(() => setDark(document.documentElement.classList.contains('dark')));
    ob.observe(document.documentElement, { attributes: true, attributeFilter: ['class'] });
    return () => ob.disconnect();
  }, []);
  return (
    <CodeMirror
      value={value}
      onChange={onChange}
      readOnly={readOnly}
      height="100%"
      theme={dark ? 'dark' : 'light'}
      extensions={[language === 'javascript' ? javascript() : yaml()]}
      basicSetup={{ foldGutter: true, highlightActiveLine: !readOnly, tabSize: 2 }}
      className="h-full"
    />
  );
}
